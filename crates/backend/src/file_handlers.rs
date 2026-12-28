//! File HTTP handlers. Auth + quota enforced here, bytes via FsStore.
use std::collections::{HashMap, HashSet};

use axum::{
    Json,
    body::Body,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    files::clean_path,
    index::{self, SortKey},
    ops,
    quota::Quota,
    state::{AppError, AppState, AuthUser, PendingUpload, load_user},
};

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

#[derive(Deserialize)]
pub struct ListQuery {
    #[serde(default)]
    pub prefix: String,
    #[serde(default)]
    pub sort: SortKey,
    #[serde(default)]
    pub desc: bool,
    #[serde(default)]
    pub offset: i64,
    pub limit: Option<i64>,
    /// xem thư mục của user khác (đòi hỏi được chia sẻ)
    #[serde(default)]
    pub owner: Option<Uuid>,
}

/// 1 trang của thư mục, đọc từ chỉ mục Postgres (không hỏi S3).
pub async fn list_files(
    State(s): State<AppState>,
    user: AuthUser,
    Query(q): Query<ListQuery>,
) -> Result<Json<index::Page>, AppError> {
    let parent = clean_path(&q.prefix)?;
    let oid = crate::shares::resolve(&s.db, user.id, q.owner, &parent, false).await?;
    let limit = q.limit.unwrap_or(200).clamp(0, 1000);
    Ok(Json(index::list(&s.db, oid, &parent, q.sort, q.desc, q.offset.max(0), limit).await?))
}

#[derive(Deserialize)]
pub struct SearchQuery {
    pub q: String,
    pub limit: Option<i64>,
    /// tìm trong vùng người khác chia sẻ
    #[serde(default)]
    pub owner: Option<uuid::Uuid>,
}

/// Tìm theo nội dung file .md/.txt, kèm đoạn trích quanh chỗ khớp.
pub async fn search_content(
    State(s): State<AppState>,
    user: AuthUser,
    Query(q): Query<SearchQuery>,
) -> Result<Json<Vec<crate::fulltext::Hit>>, AppError> {
    let term = q.q.trim();
    if term.chars().count() < 2 {
        return Ok(Json(vec![]));
    }
    Ok(Json(crate::fulltext::search(&s.db, user.id, term, q.limit.unwrap_or(100).clamp(1, 500)).await?))
}

#[derive(Deserialize)]
pub struct PathQuery {
    pub path: String,
}

#[derive(Deserialize)]
pub struct OutlineQuery {
    pub path: String,
    #[serde(default)]
    pub owner: Option<uuid::Uuid>,
}

pub async fn vault_outline(
    State(s): State<AppState>,
    user: AuthUser,
    Query(q): Query<OutlineQuery>,
) -> Result<Json<Option<crate::fulltext::Outline>>, AppError> {
    let path = clean_path(&q.path)?;
    let oid = crate::shares::resolve(&s.db, user.id, q.owner, &path, false).await?;
    let mut out = crate::fulltext::outline(&s.db, oid, &path).await?;
    if oid != user.id {
        // chỉ lộ file nằm trong vùng được chia sẻ
        let roots = crate::shares::granted_roots(&s.db, user.id, oid).await?;
        let ok = |p: &String| roots.iter().any(|r| p == r || p.starts_with(&format!("{r}/")));
        if let Some(o) = out.as_mut() {
            o.files.retain(|f| ok(&f.path));
            o.assets.retain(ok);
        }
    }
    Ok(Json(out))
}

/// File nào nhắc tới file này qua [[wikilink]].
pub async fn vault_backlinks(
    State(s): State<AppState>,
    user: AuthUser,
    Query(q): Query<PathQuery>,
) -> Result<Json<Vec<crate::fulltext::Backlink>>, AppError> {
    Ok(Json(crate::fulltext::backlinks(&s.db, user.id, &clean_path(&q.path)?).await?))
}

pub async fn search_files(
    State(s): State<AppState>,
    user: AuthUser,
    Query(q): Query<SearchQuery>,
) -> Result<Json<Vec<index::Row>>, AppError> {
    let term = q.q.trim();
    if term.is_empty() {
        return Ok(Json(vec![]));
    }
    let limit = q.limit.unwrap_or(200).clamp(1, 1000);
    let Some(o) = q.owner.filter(|o| *o != user.id) else {
        return Ok(Json(index::search(&s.db, user.id, term, limit).await?));
    };
    // người khác: chỉ trả kết quả nằm trong các share dành cho mình
    let mut rows = Vec::new();
    for r in crate::shares::granted_roots(&s.db, user.id, o).await? {
        rows.extend(index::search_under(&s.db, o, &r, term, limit).await?);
    }
    Ok(Json(rows))
}

#[derive(Deserialize)]
pub struct SyncListQuery {
    #[serde(default)]
    pub prefix: String,
    #[serde(default)]
    pub cursor: String,
    pub limit: Option<i64>,
}

/// Liệt kê đệ quy cả cây dưới `prefix` cho app desktop đồng bộ (phân trang bằng cursor).
pub async fn sync_list(
    State(s): State<AppState>,
    user: AuthUser,
    Query(q): Query<SyncListQuery>,
) -> Result<Json<serde_json::Value>, AppError> {
    let prefix = clean_path(&q.prefix)?;
    if !prefix.is_empty() && ops::kind(&s.db, user.id, &prefix).await? != Some(true) {
        return Err(AppError::NotFound("folder not found".into()));
    }
    let limit = q.limit.unwrap_or(5000).clamp(1, 10_000);
    let (entries, next) = index::sync_list(&s.db, user.id, &prefix, &q.cursor, limit).await?;
    Ok(Json(serde_json::json!({ "entries": entries, "next": next })))
}

/// Parse "bytes=a-b" | "bytes=a-" | "bytes=-n" -> [start, end). None = không hợp lệ/không có.
pub fn parse_range(h: &str, size: u64) -> Option<(u64, u64)> {
    let r = h.strip_prefix("bytes=")?;
    if r.contains(',') || size == 0 {
        return None;
    }
    let (a, b) = r.split_once('-')?;
    let (start, end) = match (a.trim(), b.trim()) {
        ("", n) => {
            let n: u64 = n.parse().ok()?;
            (size.saturating_sub(n), size)
        }
        (a, "") => (a.parse().ok()?, size),
        (a, b) => (a.parse().ok()?, b.parse::<u64>().ok()?.saturating_add(1).min(size)),
    };
    (start < end).then_some((start, end))
}

/// Stream từ store, không nạp cả file vào RAM. Hỗ trợ Range (tua video, tải tiếp).
/// <video>/<audio> không gửi được Bearer -> chấp nhận token qua ?t=.
pub async fn download(
    State(s): State<AppState>,
    headers: HeaderMap,
    Path(path): Path<String>,
    Query(q): Query<std::collections::HashMap<String, String>>,
) -> Result<Response, AppError> {
    // ?dl=<token tải 1 file> (link tải trực tiếp) hoặc đăng nhập thường.
    let dl = match q.get("dl") {
        Some(t) => {
            let c = crate::auth::verify_dl_token(t, &s.dec).map_err(AppError::Auth)?;
            if clean_path(&c.path)? != clean_path(&path)? {
                return Err(AppError::Forbidden("token không dành cho file này".into()));
            }
            Some(c.sub)
        }
        None => None,
    };
    let user = match dl {
        Some(id) => crate::state::AuthUser { id, admin: false },
        None => crate::thumb::auth_opt(&headers, &q, &s).await.ok_or_else(|| AppError::Auth("missing token".into()))?,
    };
    // đọc file của user khác: đòi hỏi được chia sẻ (xem). Token dl đã mang sẵn owner.
    let oid = crate::shares::resolve(&s.db, user.id, q.get("owner").and_then(|v| v.parse().ok()), &path, false).await?;
    let meta = s.store.stat(oid, &path).await?;
    if meta.is_dir() {
        return Err(AppError::BadRequest("not a file (use ?prefix= to list)".into()));
    }
    let size = meta.content_length();
    let range = headers.get(header::RANGE).and_then(|v| v.to_str().ok()).map(|h| parse_range(h, size));
    let (start, end, status) = match range {
        Some(Some((a, b))) => (a, b, StatusCode::PARTIAL_CONTENT),
        Some(None) => {
            return Ok(Response::builder()
                .status(StatusCode::RANGE_NOT_SATISFIABLE)
                .header(header::CONTENT_RANGE, format!("bytes */{size}"))
                .body(Body::empty())
                .unwrap());
        }
        None => (0, size, StatusCode::OK),
    };
    let key = s.store.key(oid, &path)?;
    let stream = s
        .store
        .op
        .reader_with(&key)
        .chunk(4 * 1024 * 1024)
        .await
        .map_err(crate::files::StoreError::from)?
        .into_bytes_stream(start..end)
        .await
        .map_err(crate::files::StoreError::from)?;
    let mut res = Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, crate::routes::content_type(&path))
        .header(header::CONTENT_LENGTH, end - start)
        .header(header::ACCEPT_RANGES, "bytes");
    if status == StatusCode::PARTIAL_CONTENT {
        res = res.header(header::CONTENT_RANGE, format!("bytes {start}-{}/{size}", end - 1));
    }
    if dl.is_some() {
        let name = path.rsplit('/').next().unwrap_or("file");
        res = res.header(header::CONTENT_DISPOSITION, format!("attachment; filename*=UTF-8''{}", pct(name)));
    }
    Ok(res.body(Body::from_stream(stream)).unwrap())
}

/// Percent-encode cho `filename*` (RFC 5987): tên tiếng Việt/khoảng trắng vẫn đúng.
fn pct(s: &str) -> String {
    s.bytes()
        .map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") })
        .collect()
}

#[derive(Deserialize)]
pub struct DlBody {
    pub path: String,
    /// tải file của user khác (đòi hỏi được chia sẻ)
    #[serde(default)]
    pub owner: Option<Uuid>,
}

/// Cấp token tải 1 file (10 phút) để trình duyệt tự stream xuống đĩa, không qua RAM của tab.
pub async fn dl_token(State(s): State<AppState>, user: AuthUser, Json(b): Json<DlBody>) -> Result<Json<serde_json::Value>, AppError> {
    let p = clean_path(&b.path)?;
    let oid = crate::shares::resolve(&s.db, user.id, b.owner, &p, false).await?;
    if s.store.stat(oid, &p).await?.is_dir() {
        return Err(AppError::BadRequest("not a file".into()));
    }
    let t = crate::auth::create_dl_token(oid, &p, &s.enc).map_err(AppError::Internal)?;
    Ok(Json(serde_json::json!({ "token": t })))
}

/// Xoá = chuyển vào thùng rác (file hoặc cả thư mục). Xoá trong vùng được chia sẻ cần quyền sửa, vào thùng rác của chủ file.
pub async fn delete_file(
    State(s): State<AppState>,
    user: AuthUser,
    Path(path): Path<String>,
    Query(q): Query<HashMap<String, String>>,
) -> Result<Json<ops::TrashItem>, AppError> {
    let p = ops::user_path(&path)?;
    let oid = crate::shares::resolve(&s.db, user.id, q.get("owner").and_then(|v| v.parse().ok()), &p, true).await?;
    // chạy tách khỏi request: client ngắt/timeout không cắt ngang việc chuyển vào thùng rác
    let t = tokio::spawn(async move { ops::trash(&s.db, &s.store, oid, &p).await }).await.map_err(|e| AppError::Internal(e.to_string()))??;
    Ok(Json(t))
}

#[derive(Deserialize)]
pub struct MkdirBody {
    pub path: String,
    #[serde(default)]
    pub owner: Option<Uuid>,
}

pub async fn mkdir(State(s): State<AppState>, user: AuthUser, Json(b): Json<MkdirBody>) -> Result<StatusCode, AppError> {
    let p = ops::user_path(&b.path)?;
    let oid = crate::shares::resolve(&s.db, user.id, b.owner, &p, true).await?;
    ops::mkdir(&s.db, oid, &p).await?;
    Ok(StatusCode::CREATED)
}

#[derive(Deserialize)]
pub struct MoveBody {
    pub from: String,
    pub to: String,
    /// di chuyển trong vùng được chia sẻ (from/to cùng 1 chủ, cần quyền sửa)
    #[serde(default)]
    pub owner: Option<Uuid>,
    /// đích đã có: gộp, file trùng thì overwrite | skip | keep_both
    #[serde(default)]
    pub on_conflict: Option<ops::OnConflict>,
}

/// Đổi tên + di chuyển. Trả về {files} hoặc {job} nếu thư mục lớn (chạy nền).
pub async fn move_entry(State(s): State<AppState>, user: AuthUser, Json(b): Json<MoveBody>) -> Result<Response, AppError> {
    xfer(s, user, b, false).await
}

/// Sao chép file/thư mục. Trả về {files} hoặc {job}.
pub async fn copy_entry(State(s): State<AppState>, user: AuthUser, Json(b): Json<MoveBody>) -> Result<Response, AppError> {
    xfer(s, user, b, true).await
}

async fn xfer(s: AppState, user: AuthUser, b: MoveBody, copy: bool) -> Result<Response, AppError> {
    let (from, to) = (ops::user_path(&b.from)?, ops::user_path(&b.to)?);
    let oid = crate::shares::resolve(&s.db, user.id, b.owner, &from, true).await?;
    crate::shares::resolve(&s.db, user.id, b.owner, &to, true).await?;
    let pol = b.on_conflict;
    // đích đã có mà chưa chọn cách xử lý: 409 kèm code để client hỏi rồi gửi lại
    match ops::check_dest(&s.db, oid, &from, &to, pol).await {
        Err(AppError::Conflict(m)) if m == ops::EXISTS => {
            let body = serde_json::json!({ "error": m, "code": "exists" }).to_string();
            return Ok((StatusCode::CONFLICT, [(header::CONTENT_TYPE, "application/json")], body).into_response());
        }
        r => r?,
    };
    let big = ops::count_files(&s.db, oid, &from).await? > crate::jobs::MIN_FILES;
    let run = move |db: sqlx::PgPool, store: crate::files::Store, prog: std::sync::Arc<crate::jobs::Progress>| async move {
        if copy {
            ops::copy_with(&db, &store, oid, &from, &to, pol, &prog).await
        } else {
            ops::move_with(&db, &store, oid, &from, &to, pol, &prog).await
        }
    };
    if !big {
        // tách khỏi request: client ngắt kết nối không cắt ngang giữa chừng
        let n = tokio::spawn(run(s.db.clone(), s.store.clone(), Default::default())).await.map_err(|e| AppError::Internal(e.to_string()))??;
        return Ok(Json(serde_json::json!({ "files": n })).into_response());
    }
    let id = crate::jobs::spawn(user.id, move |p| run(s.db.clone(), s.store.clone(), p));
    Ok(Json(serde_json::json!({ "job": id })).into_response())
}

pub async fn list_trash(State(s): State<AppState>, user: AuthUser) -> Result<Json<Vec<ops::TrashItem>>, AppError> {
    Ok(Json(ops::list_trash(&s.db, user.id).await?))
}

pub async fn restore_trash(
    State(s): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<ops::TrashItem>, AppError> {
    let t = tokio::spawn(async move { ops::restore(&s.db, &s.store, user.id, id).await }).await.map_err(|e| AppError::Internal(e.to_string()))??;
    Ok(Json(t))
}

pub async fn purge_trash(State(s): State<AppState>, user: AuthUser, Path(id): Path<Uuid>) -> Result<StatusCode, AppError> {
    ops::purge(&s.db, &s.store, user.id, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn empty_trash(State(s): State<AppState>, user: AuthUser) -> Result<StatusCode, AppError> {
    for t in ops::list_trash(&s.db, user.id).await? {
        ops::purge(&s.db, &s.store, user.id, t.id).await?;
    }
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub struct InitBody {
    pub path: String,
    pub size: u64,
    /// mtime gốc của file (unix giây), giữ lại thay vì lấy giờ upload.
    pub mtime: Option<i64>,
    /// upload vào thư mục được chia sẻ (cần quyền sửa, quota tính cho chủ file)
    #[serde(default)]
    pub owner: Option<Uuid>,
}

#[derive(Serialize)]
pub struct InitOut {
    pub id: String,
}

/// Start a resumable upload. Quota pre-checked; bytes flow via PUT chunk.
/// Upload dở lưu ở Postgres (bảng uploads) + file .part trên đĩa -> rớt mạng,
/// F5 hay restart server đều resume được (7 ngày). Gửi lại cùng path+size là chạy tiếp.
pub async fn init_upload(
    State(s): State<AppState>,
    user: AuthUser,
    Json(b): Json<InitBody>,
) -> Result<Json<InitOut>, AppError> {
    if b.size > 100 * 1024 * 1024 * 1024 {
        return Err(AppError::BadRequest("file too large (max 100GiB)".into()));
    }
    let row = load_user(&s.db, user.id).await?;
    ops::upload_path(&b.path)?; // validate early, chặn ghi vào .nextkloud (trừ file cài đặt client)
    let oid = crate::shares::resolve(&s.db, user.id, b.owner, &b.path, true).await?;
    ops::check_file_target(&s.db, oid, &clean_path(&b.path)?).await?;
    // quota tính cho chủ vùng (chủ file khi upload vào thư mục được chia sẻ)
    let orow = if oid == user.id { row } else { load_user(&s.db, oid).await? };
    let oq = Quota::new(orow.quota_limit.max(0) as u64, orow.quota_used.max(0) as u64);
    oq.can_add(b.size).map_err(|e| AppError::Conflict(format!("quota exceeded: {e}")))?;
    // dọn upload dở quá 7 ngày của user này
    let old: Vec<(String, Uuid)> = sqlx::query_as("SELECT id, owner FROM uploads WHERE user_id = $1 AND created_at < $2")
        .bind(user.id)
        .bind(now() - 7 * 86_400)
        .fetch_all(&s.db)
        .await?;
    for (id, ow) in old {
        let _ = std::fs::remove_file(s.store.stage_path(ow, &id));
    }
    sqlx::query("DELETE FROM uploads WHERE user_id = $1 AND created_at < $2").bind(user.id).bind(now() - 7 * 86_400).execute(&s.db).await?;
    let pc = clean_path(&b.path)?;
    // còn dở cùng file (path+size+mtime) và file .part còn nguyên -> trả id cũ để chạy tiếp.
    // Không có mtime (Blob, saveText) thì không resume: khác nội dung cùng size sẽ bị ghép lẫn.
    let resume: Option<(String, i64)> = sqlx::query_as(
        "SELECT id, received FROM uploads WHERE user_id = $1 AND owner = $2 AND path = $3 AND size = $4 AND mtime = $5 ORDER BY created_at DESC LIMIT 1",
    )
    .bind(user.id)
    .bind(oid)
    .bind(&pc)
    .bind(b.size as i64)
    .bind(b.mtime)
    .fetch_optional(&s.db)
    .await?;
    if let Some((id, received)) = resume {
        let part = s.store.stage_path(oid, &id);
        let len = std::fs::metadata(&part).map(|m| m.len() as i64).unwrap_or(-1);
        if len == received {
            s.uploads.lock().await.insert(
                id.clone(),
                PendingUpload { user_id: user.id, owner: oid, path: b.path, size: b.size, mtime: b.mtime },
            );
            return Ok(Json(InitOut { id }));
        }
        let _ = std::fs::remove_file(part);
        sqlx::query("DELETE FROM uploads WHERE id = $1").bind(&id).execute(&s.db).await?;
    }
    let id = Uuid::new_v4().to_string();
    sqlx::query("INSERT INTO uploads (id, user_id, owner, path, size, mtime, received, created_at) VALUES ($1,$2,$3,$4,$5,$6,0,$7)")
        .bind(&id)
        .bind(user.id)
        .bind(oid)
        .bind(&pc)
        .bind(b.size as i64)
        .bind(b.mtime)
        .bind(now())
        .execute(&s.db)
        .await?;
    s.uploads.lock().await.insert(
        id.clone(),
        PendingUpload { user_id: user.id, owner: oid, path: b.path, size: b.size, mtime: b.mtime },
    );
    Ok(Json(InitOut { id }))
}

/// Tìm upload đang dở của chính mình (để resume sau F5): cùng vùng, path và size.
pub async fn upload_active(
    State(s): State<AppState>,
    user: AuthUser,
    Query(q): Query<HashMap<String, String>>,
) -> Result<Json<serde_json::Value>, AppError> {
    let path = q.get("path").map(String::as_str).unwrap_or("");
    let owner: Option<Uuid> = q.get("owner").and_then(|v| v.parse().ok());
    let oid = crate::shares::resolve(&s.db, user.id, owner, path, true).await?;
    let pc = clean_path(path)?;
    let size: i64 = q.get("size").and_then(|v| v.parse().ok()).unwrap_or(-1);
    let mtime: Option<i64> = q.get("mtime").and_then(|v| v.parse().ok());
    let row: Option<(String, i64, i64)> = sqlx::query_as(
        "SELECT id, received, size FROM uploads WHERE user_id = $1 AND owner = $2 AND path = $3 AND ($4 < 0 OR size = $4) AND mtime = $5 ORDER BY created_at DESC LIMIT 1",
    )
    .bind(user.id)
    .bind(oid)
    .bind(&pc)
    .bind(size)
    .bind(mtime)
    .fetch_optional(&s.db)
    .await?;
    match row {
        Some((id, received, size)) => Ok(Json(serde_json::json!({ "id": id, "received": received, "size": size }))),
        None => Ok(Json(serde_json::Value::Null)),
    }
}

/// Số byte đã nhận của 1 upload (client lệch offset thì hỏi lại rồi chạy tiếp từ đây).
pub async fn upload_status(
    State(s): State<AppState>,
    user: AuthUser,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, AppError> {
    let row: Option<(Uuid, Uuid, String, i64, i64)> =
        sqlx::query_as("SELECT user_id, owner, path, size, received FROM uploads WHERE id = $1").bind(&id).fetch_optional(&s.db).await?;
    match row {
        Some((uid, oid, path, size, received)) if uid == user.id => {
            Ok(Json(serde_json::json!({ "id": id, "owner": oid, "path": path, "size": size, "received": received })))
        }
        _ => Err(AppError::NotFound("upload gone".into())),
    }
}

/// Lấy PendingUpload từ RAM, rớt thì dựng lại từ Postgres (sau restart server).
async fn pending(s: &AppState, user: Uuid, id: &str) -> Result<PendingUpload, AppError> {
    if let Some(p) = s.uploads.lock().await.get(id).cloned() {
        if p.user_id != user {
            return Err(AppError::Forbidden("not your upload".into()));
        }
        return Ok(p);
    }
    let row: Option<(Uuid, Uuid, String, i64, Option<i64>)> =
        sqlx::query_as("SELECT user_id, owner, path, size, mtime FROM uploads WHERE id = $1").bind(id).fetch_optional(&s.db).await?;
    match row {
        Some((uid, owner, path, size, mtime)) if uid == user => {
            let p = PendingUpload { user_id: uid, owner, path, size: size as u64, mtime };
            s.uploads.lock().await.insert(id.to_string(), p.clone());
            Ok(p)
        }
        _ => Err(AppError::NotFound("upload gone".into())),
    }
}

#[derive(Deserialize)]
pub struct ChunkQuery {
    pub offset: u64,
}

/// Append bytes at exactly `offset` (client retries safely). Max 64MiB per chunk.
pub async fn put_chunk(
    State(s): State<AppState>,
    user: AuthUser,
    Path(id): Path<String>,
    Query(q): Query<ChunkQuery>,
    body: axum::body::Bytes,
) -> Result<Json<HashMap<String, u64>>, AppError> {
    if body.len() > 64 * 1024 * 1024 {
        return Err(AppError::BadRequest("chunk too large (max 64MiB)".into()));
    }
    let pend = pending(&s, user.id, &id).await?;
    let received = s.store.write_chunk(pend.owner, &id, q.offset, &body)?;
    sqlx::query("UPDATE uploads SET received = $2 WHERE id = $1").bind(&id).bind(received as i64).execute(&s.db).await?;
    let mut map = HashMap::new();
    map.insert("received".to_string(), received);
    Ok(Json(map))
}

pub async fn complete_upload(
    State(s): State<AppState>,
    user: AuthUser,
    Path(id): Path<String>,
) -> Result<StatusCode, AppError> {
    let pend = pending(&s, user.id, &id).await?;
    ops::check_file_target(&s.db, pend.owner, &clean_path(&pend.path)?).await?;
    let row = load_user(&s.db, pend.owner).await?;
    let mut q = Quota::new(row.quota_limit.max(0) as u64, row.quota_used.max(0) as u64);
    // ghi đè: giữ bản cũ (lỗi chép version không chặn upload)
    if let Err(e) = crate::versions::snapshot(&s.store, pend.owner, &pend.path).await {
        tracing::warn!("version snapshot {}: {e}", pend.path);
    }
    let r = s.store.complete(pend.owner, &id, &pend.path, pend.size, pend.mtime, &mut q).await;
    // Clean staging on failure so retries start fresh.
    if r.is_err() {
        let _ = std::fs::remove_file(s.store.stage_path(pend.owner, &id));
    }
    let mtime = r?;
    // Cộng phần chênh (file mới, hoặc chênh khi ghi đè), không ghi đè giá trị: upload song song không lệch.
    sqlx::query("UPDATE users SET quota_used = GREATEST(0, quota_used + $1) WHERE id = $2")
        .bind(q.used_bytes as i64 - row.quota_used.max(0))
        .bind(pend.owner)
        .execute(&s.db)
        .await?;
    let p = clean_path(&pend.path)?;
    index::add_file(&s.db, pend.owner, &p, pend.size, mtime).await?;
    crate::dedup::poke();
    crate::fulltext::put_from_store(&s.db, &s.store, pend.owner, &p, pend.size).await;
    sqlx::query("DELETE FROM uploads WHERE id = $1").bind(&id).execute(&s.db).await?;
    s.uploads.lock().await.remove(&id);
    Ok(StatusCode::CREATED)
}

/// Giới hạn upload theo lô (nhiều file nhỏ trong 1 request).
pub const BATCH_MAX_FILE: u64 = 1024 * 1024;
pub const BATCH_MAX_FILES: usize = 500;
pub const BATCH_MAX_BYTES: u64 = 32 * 1024 * 1024;

#[derive(Deserialize)]
pub struct BatchFile {
    pub path: String,
    pub size: u64,
    pub mtime: Option<i64>,
}

#[derive(Deserialize)]
pub struct BatchHead {
    pub files: Vec<BatchFile>,
    /// ghi vào thư mục được chia sẻ (cần quyền sửa, quota tính cho chủ file)
    #[serde(default)]
    pub owner: Option<Uuid>,
}

#[derive(Serialize)]
pub struct BatchResult {
    pub path: String,
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

fn err_text(e: AppError) -> String {
    match e {
        AppError::Auth(m) | AppError::Forbidden(m) | AppError::NotFound(m) | AppError::Conflict(m) | AppError::BadRequest(m) | AppError::TooMany(m) | AppError::Internal(m) => m,
        AppError::Store(e) => err_text(e.into()),
        AppError::Db(e) => {
            tracing::error!("db: {e}");
            "database error".into()
        }
    }
}

/// Body: [u32 LE độ dài header][header JSON][bytes các file nối liền theo thứ tự]. Trả kết quả từng file.
pub async fn batch_upload(
    State(s): State<AppState>,
    user: AuthUser,
    body: axum::body::Bytes,
) -> Result<Json<Vec<BatchResult>>, AppError> {
    let bad = |m: &str| AppError::BadRequest(m.into());
    let hl = body.get(..4).map(|b| u32::from_le_bytes(b.try_into().unwrap()) as usize).ok_or_else(|| bad("missing header"))?;
    let start = 4usize.checked_add(hl).filter(|&e| e <= body.len()).ok_or_else(|| bad("bad header length"))?;
    let head: BatchHead = serde_json::from_slice(&body[4..start]).map_err(|e| AppError::BadRequest(format!("bad header: {e}")))?;
    if head.files.len() > BATCH_MAX_FILES {
        return Err(bad("too many files (max 500)"));
    }
    if head.files.iter().any(|f| f.size > BATCH_MAX_FILE) {
        return Err(bad("file too large for batch (max 1MiB)"));
    }
    // trùng path trong 1 lô: quota bị trừ bản cũ 2 lần
    if head.files.iter().map(|f| f.path.trim_matches('/')).collect::<HashSet<_>>().len() != head.files.len() {
        return Err(bad("duplicate path in batch"));
    }
    let total: u64 = head.files.iter().map(|f| f.size).sum();
    if total > BATCH_MAX_BYTES || total != (body.len() - start) as u64 {
        return Err(bad("body size mismatch"));
    }
    let (owner, mut off) = (head.owner, start);
    let jobs: Vec<_> = head
        .files
        .into_iter()
        .map(|f| {
            let data = body.slice(off..off + f.size as usize);
            off += f.size as usize;
            (f, data)
        })
        .collect();
    // vài file song song, giữ thứ tự kết quả
    use futures::StreamExt;
    let out = futures::stream::iter(jobs)
        .map(|(f, data)| {
            let s = &s;
            async move {
                let r = batch_one(s, user.id, owner, &f, &data).await;
                BatchResult { path: f.path, ok: r.is_ok(), error: r.err().map(err_text) }
            }
        })
        .buffered(8)
        .collect()
        .await;
    Ok(Json(out))
}

/// 1 file của lô: giống complete_upload (quota, version, chỉ mục, fulltext).
async fn batch_one(s: &AppState, me: Uuid, owner: Option<Uuid>, f: &BatchFile, data: &[u8]) -> Result<(), AppError> {
    ops::upload_path(&f.path)?;
    let oid = crate::shares::resolve(&s.db, me, owner, &f.path, true).await?;
    ops::check_file_target(&s.db, oid, &clean_path(&f.path)?).await?;
    let row = load_user(&s.db, oid).await?;
    let mut q = Quota::new(row.quota_limit.max(0) as u64, row.quota_used.max(0) as u64);
    if let Err(e) = crate::versions::snapshot(&s.store, oid, &f.path).await {
        tracing::warn!("version snapshot {}: {e}", f.path);
    }
    // qua staging như upload thường rồi complete (tính quota, ghi mtime)
    let id = format!("batch-{}", Uuid::new_v4());
    let r = match s.store.write_chunk(oid, &id, 0, data) {
        Ok(_) => s.store.complete(oid, &id, &f.path, f.size, f.mtime, &mut q).await,
        Err(e) => Err(e),
    };
    if r.is_err() {
        let _ = std::fs::remove_file(s.store.stage_path(oid, &id));
    }
    let mtime = r?;
    sqlx::query("UPDATE users SET quota_used = GREATEST(0, quota_used + $1) WHERE id = $2")
        .bind(q.used_bytes as i64 - row.quota_used.max(0))
        .bind(oid)
        .execute(&s.db)
        .await?;
    let p = clean_path(&f.path)?;
    index::add_file(&s.db, oid, &p, f.size, mtime).await?;
    crate::dedup::poke();
    crate::fulltext::put_from_store(&s.db, &s.store, oid, &p, f.size).await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::parse_range;
    use super::{pending, upload_active, upload_status, ChunkQuery, InitBody};
    use crate::state::{AppState, AuthUser};
    use axum::extract::{Path, Query, State};
    use std::collections::HashMap;

    #[test]
    fn pct_filename() {
        assert_eq!(super::pct("Báo cáo 1.pdf"), "B%C3%A1o%20c%C3%A1o%201.pdf");
    }

    #[test]
    fn range_parsing() {
        assert_eq!(parse_range("bytes=0-99", 1000), Some((0, 100)));
        assert_eq!(parse_range("bytes=900-", 1000), Some((900, 1000)));
        assert_eq!(parse_range("bytes=-100", 1000), Some((900, 1000)));
        assert_eq!(parse_range("bytes=0-5000", 1000), Some((0, 1000))); // clamp
        assert_eq!(parse_range("bytes=1000-", 1000), None);
        assert_eq!(parse_range("bytes=5-2", 1000), None);
        assert_eq!(parse_range("bytes=0-1,5-9", 1000), None);
        assert_eq!(parse_range("items=0-1", 1000), None);
    }

    async fn up_state() -> Option<(AppState, uuid::Uuid)> {
        let Some((db, u)) = crate::kanban::tests::db_user().await else { return None };
        let (store, _) = crate::files::tests::tmp_store(&format!("up-{}", uuid::Uuid::new_v4())); // mỗi test 1 thư mục: chạy song song không xoá của nhau
        Some((
            AppState {
                db,
                store,
                enc: jsonwebtoken::EncodingKey::from_secret(b"t"),
                dec: jsonwebtoken::DecodingKey::from_secret(b"t"),
                uploads: std::sync::Arc::new(tokio::sync::Mutex::new(HashMap::new())),
                http: reqwest::Client::new(),
                tts_url: String::new(),
                vaults: Default::default(),
            },
            u,
        ))
    }

    #[tokio::test]
    async fn upload_resume_across_restart() {
        let Some((s, u)) = up_state().await else { return };
        let auth = AuthUser { id: u, admin: false };
        let data = vec![7u8; 100];
        // init -> gửi nửa đầu
        let id = super::init_upload(State(s.clone()), auth.clone(), axum::Json(InitBody { path: "r.bin".into(), size: 100, mtime: Some(1000), owner: None }))
            .await
            .unwrap()
            .0
            .id;
        super::put_chunk(State(s.clone()), auth.clone(), Path(id.clone()), Query(ChunkQuery { offset: 0 }), axum::body::Bytes::from(data[..40].to_vec()))
            .await
            .unwrap();
        // "restart server": RAM mất, Postgres + .part còn
        s.uploads.lock().await.clear();
        let st = upload_status(State(s.clone()), auth.clone(), Path(id.clone())).await.unwrap();
        assert_eq!(st.0["received"], 40);
        // active lookup thấy upload dở
        let mut q = HashMap::new();
        q.insert("path".to_string(), "r.bin".to_string());
        q.insert("size".to_string(), "100".to_string());
        q.insert("mtime".to_string(), "999".to_string());
        // cùng path+size nhưng khác mtime (file khác): không được ghép vào upload dở
        let a = upload_active(State(s.clone()), auth.clone(), Query(q.clone())).await.unwrap();
        assert!(a.0.is_null());
        q.insert("mtime".to_string(), "1000".to_string());
        let a = upload_active(State(s.clone()), auth.clone(), Query(q)).await.unwrap();
        assert_eq!(a.0["id"], id);
        // gửi tiếp từ received -> xong
        super::put_chunk(State(s.clone()), auth.clone(), Path(id.clone()), Query(ChunkQuery { offset: 40 }), axum::body::Bytes::from(data[40..].to_vec()))
            .await
            .unwrap();
        super::complete_upload(State(s.clone()), auth.clone(), Path(id.clone())).await.unwrap();
        let st2: Option<(i64,)> = sqlx::query_as("SELECT size FROM files WHERE user_id = $1 AND path = 'r.bin'").bind(u).fetch_optional(&s.db).await.unwrap();
        assert_eq!(st2, Some((100,)));
        // xong thì active không còn
        let mut q2 = HashMap::new();
        q2.insert("path".to_string(), "r.bin".to_string());
        assert!(upload_active(State(s.clone()), auth, Query(q2)).await.unwrap().0.is_null());
        let _ = pending(&s, u, &id).await;
    }

    #[tokio::test]
    async fn big_move_runs_as_job_and_conflict_has_code() {
        let Some((db, u)) = crate::kanban::tests::db_user().await else { return };
        let (store, _) = crate::files::tests::tmp_store("movejob");
        let n = crate::jobs::MIN_FILES as usize + 1;
        for i in 0..n {
            let p = format!("big/{i}.txt");
            store.op.write(&format!("{u}/{p}"), b"x".to_vec()).await.unwrap();
            crate::index::add_file(&db, u, &p, 1, 1).await.unwrap();
        }
        sqlx::query("UPDATE users SET quota_used = $2 WHERE id = $1").bind(u).bind(n as i64).execute(&db).await.unwrap();
        crate::ops::mkdir(&db, u, "dst/big").await.unwrap();
        let s = AppState {
            db,
            store,
            enc: jsonwebtoken::EncodingKey::from_secret(b"t"),
            dec: jsonwebtoken::DecodingKey::from_secret(b"t"),
            uploads: Default::default(),
            http: reqwest::Client::new(),
            tts_url: String::new(),
            vaults: Default::default(),
        };
        let auth = AuthUser { id: u, admin: false };
        let body = |pol: Option<&str>| {
            serde_json::from_value::<super::MoveBody>(serde_json::json!({ "from": "big", "to": "dst/big", "on_conflict": pol })).unwrap()
        };
        let json = |r: axum::response::Response| async move {
            let st = r.status();
            (st, serde_json::from_slice::<serde_json::Value>(&axum::body::to_bytes(r.into_body(), 1 << 20).await.unwrap()).unwrap())
        };
        // đích đã có -> 409 kèm code để client hỏi
        let (st, v) = json(super::move_entry(State(s.clone()), auth.clone(), axum::Json(body(None))).await.unwrap()).await;
        assert_eq!((st.as_u16(), v["code"].as_str()), (409, Some("exists")));
        // chọn gộp -> thư mục lớn chạy nền, trả job id
        let (_, v) = json(super::move_entry(State(s.clone()), auth.clone(), axum::Json(body(Some("skip")))).await.unwrap()).await;
        let id: uuid::Uuid = v["job"].as_str().unwrap().parse().unwrap();
        let done = loop {
            let r = crate::jobs::status(auth.clone(), Path(id)).await.unwrap().0;
            if r["state"] != "running" {
                break r;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        };
        assert_eq!((done["state"].as_str(), done["files"].as_u64(), done["total"].as_u64()), (Some("done"), Some(n as u64), Some(n as u64)));
        assert_eq!(crate::ops::count_files(&s.db, u, "dst/big").await.unwrap(), n as i64);
        assert!(crate::ops::kind(&s.db, u, "big").await.unwrap().is_none());
        // user khác không đọc được job
        assert!(crate::jobs::status(AuthUser { id: uuid::Uuid::new_v4(), admin: false }, Path(id)).await.is_err());
    }

    /// Đóng gói body lô: [u32 LE độ dài header][header JSON][bytes].
    fn batch_body(owner: Option<uuid::Uuid>, files: &[(&str, &[u8])]) -> axum::body::Bytes {
        let fs: Vec<_> = files.iter().map(|(p, d)| serde_json::json!({ "path": p, "size": d.len(), "mtime": 1000 })).collect();
        let head = serde_json::to_vec(&serde_json::json!({ "owner": owner, "files": fs })).unwrap();
        let mut b = (head.len() as u32).to_le_bytes().to_vec();
        b.extend(head);
        files.iter().for_each(|(_, d)| b.extend_from_slice(d));
        b.into()
    }

    async fn used(s: &AppState, u: uuid::Uuid) -> i64 {
        sqlx::query_as::<_, (i64,)>("SELECT quota_used FROM users WHERE id = $1").bind(u).fetch_one(&s.db).await.unwrap().0
    }

    #[tokio::test]
    async fn batch_writes_and_reports_per_file() {
        let Some((s, u)) = up_state().await else { return };
        let auth = AuthUser { id: u, admin: false };
        let body = batch_body(None, &[("a/x.txt", b"hello"), (".nextkloud/evil", b"no"), ("empty.bin", b""), ("b.md", b"# t")]);
        let r = super::batch_upload(State(s.clone()), auth.clone(), body).await.unwrap().0;
        let ok: Vec<bool> = r.iter().map(|x| x.ok).collect();
        assert_eq!(ok, [true, false, true, true]); // path hệ thống bị chặn, file khác vẫn ghi
        assert!(r[1].error.is_some());
        let got = s.store.op.read(&s.store.key(u, "a/x.txt").unwrap()).await.unwrap().to_vec();
        assert_eq!(got, b"hello");
        let n: (i64,) = sqlx::query_as("SELECT count(*) FROM files WHERE user_id = $1 AND NOT is_dir").bind(u).fetch_one(&s.db).await.unwrap();
        assert_eq!(n.0, 3);
        assert_eq!(used(&s, u).await, 8);
        // ghi đè: quota tính phần chênh + giữ bản cũ
        super::batch_upload(State(s.clone()), auth.clone(), batch_body(None, &[("a/x.txt", b"hi")])).await.unwrap();
        assert_eq!(used(&s, u).await, 5);
        let v = crate::versions::list(State(s.clone()), auth.clone(), Query(crate::versions::VQuery { path: "a/x.txt".into(), ts: None })).await.unwrap();
        assert_eq!(v.0.len(), 1);
        // vượt quota: file đó lỗi
        sqlx::query("UPDATE users SET quota_limit = 6 WHERE id = $1").bind(u).execute(&s.db).await.unwrap();
        let r = super::batch_upload(State(s.clone()), auth.clone(), batch_body(None, &[("big.bin", b"0123456789")])).await.unwrap().0;
        assert!(!r[0].ok);
        assert_eq!(used(&s, u).await, 5);
    }

    #[tokio::test]
    async fn batch_rejects_bad_framing() {
        let Some((s, u)) = up_state().await else { return };
        let auth = AuthUser { id: u, admin: false };
        let mut b = batch_body(None, &[("a.txt", b"abc")]).to_vec();
        b.pop(); // thiếu 1 byte
        assert!(super::batch_upload(State(s.clone()), auth.clone(), b.into()).await.is_err());
        assert!(super::batch_upload(State(s.clone()), auth.clone(), axum::body::Bytes::from_static(&[9, 9, 9, 9, 1])).await.is_err());
        let big = vec![0u8; super::BATCH_MAX_FILE as usize + 1];
        assert!(super::batch_upload(State(s.clone()), auth.clone(), batch_body(None, &[("a.bin", &big)])).await.is_err());
        // trùng path trong 1 lô
        assert!(super::batch_upload(State(s.clone()), auth.clone(), batch_body(None, &[("d.txt", b"1"), ("d.txt", b"2")])).await.is_err());
        // ghi đè lên thư mục / ghi dưới 1 file: từng file báo lỗi, thư mục giữ nguyên
        super::batch_upload(State(s.clone()), auth.clone(), batch_body(None, &[("dir/in.txt", b"x"), ("f.txt", b"y")])).await.unwrap();
        let r = super::batch_upload(State(s.clone()), auth, batch_body(None, &[("dir", b"z"), ("f.txt/sub.txt", b"w")])).await.unwrap().0;
        assert!(r.iter().all(|x| !x.ok));
        assert_eq!(crate::ops::kind(&s.db, u, "dir").await.unwrap(), Some(true));
    }

    #[tokio::test]
    async fn batch_into_shared_folder() {
        let Some((s, a)) = up_state().await else { return };
        let b = uuid::Uuid::new_v4();
        sqlx::query("INSERT INTO users (id, username, pass_hash) VALUES ($1, $2, 'x')").bind(b).bind(format!("bt-{b}")).execute(&s.db).await.unwrap();
        let auth_b = AuthUser { id: b, admin: false };
        // chưa share: lỗi, không ghi gì
        let r = super::batch_upload(State(s.clone()), auth_b.clone(), batch_body(Some(a), &[("doc/n.txt", b"xy")])).await.unwrap().0;
        assert!(!r[0].ok);
        for perm in ["view", "edit"] {
            sqlx::query("INSERT INTO shares (id, owner, path, is_dir, target_user, permission, created_at) VALUES ($1, $2, 'doc', TRUE, $3, $4, 0)")
                .bind(uuid::Uuid::new_v4())
                .bind(a)
                .bind(b)
                .bind(perm)
                .execute(&s.db)
                .await
                .unwrap();
            let r = super::batch_upload(State(s.clone()), auth_b.clone(), batch_body(Some(a), &[("doc/n.txt", b"xy"), ("other/n.txt", b"z")])).await.unwrap().0;
            assert_eq!(r[0].ok, perm == "edit"); // chỉ xem thì không ghi được
            assert!(!r[1].ok); // ngoài vùng share
        }
        // ghi vào vùng của chủ, quota tính cho chủ
        assert!(s.store.op.read(&s.store.key(a, "doc/n.txt").unwrap()).await.is_ok());
        assert_eq!(used(&s, a).await, 2);
        assert_eq!(used(&s, b).await, 0);
    }
}
