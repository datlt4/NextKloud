//! TTS tự động: user chọn thư mục -> nền tạo sẵn mp3 cho từng đoạn của mọi file .md bên trong
//! (kể cả file thêm sau). Đoạn chia + key cache do service TTS tính (`/plan`) để khớp đúng
//! đoạn mà trình duyệt xin khi bấm nghe; mp3 đặt tên theo hash nội dung nên đoạn sửa thì tạo lại.
//! File đang mở chế độ sửa (frontend báo nhịp `/api/tts/editing`) thì chờ sửa xong mới tạo.
//! Mỗi thư mục tạm dừng/tiếp tục được và có engine riêng (vieneu|edge, chỉ đổi khi đang dừng).
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use axum::{Json, extract::State};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::index::like_escape;
use crate::state::{AppError, AppState, AuthUser};

type FileKey = (Uuid, String);

#[derive(Clone, Deserialize)]
struct Para {
    text: String,
    key: String,
    done: bool,
}

struct Plan {
    md5: String,
    engine: String,
    paras: Vec<Para>,
}

/// Thư mục theo dõi; engine đã quy về vieneu|edge ('auto' = engine mặc định của user).
struct Watch {
    user: Uuid,
    path: String,
    paused: bool,
    engine: String,
}

#[derive(Default)]
struct Shared {
    plans: HashMap<FileKey, Plan>,
    /// (user, file) đang tạo + chỉ số đoạn
    current: Option<(FileKey, usize)>,
}

/// Nhịp "đang sửa" quá hạn này coi như đã thoát chế độ sửa (tab đóng ngang).
const EDIT_TTL: Duration = Duration::from_secs(90);
/// Đoạn tạo hỏng (VienEU lỗi, service tắt): thử lại sau.
const RETRY: Duration = Duration::from_secs(600);

fn shared() -> &'static Mutex<Shared> {
    static S: OnceLock<Mutex<Shared>> = OnceLock::new();
    S.get_or_init(Default::default)
}
fn editing_map() -> &'static Mutex<HashMap<FileKey, Instant>> {
    static E: OnceLock<Mutex<HashMap<FileKey, Instant>>> = OnceLock::new();
    E.get_or_init(Default::default)
}
fn wake() -> &'static tokio::sync::Notify {
    static W: OnceLock<tokio::sync::Notify> = OnceLock::new();
    W.get_or_init(tokio::sync::Notify::new)
}
/// Tạm dừng thư mục đang tạo: bỏ ngang đoạn hiện tại.
fn cancel() -> &'static tokio::sync::Notify {
    static C: OnceLock<tokio::sync::Notify> = OnceLock::new();
    C.get_or_init(tokio::sync::Notify::new)
}

fn engine_of(e: &str) -> &'static str {
    if e == "edge" { "edge" } else { "vieneu" }
}

fn is_editing(k: &FileKey) -> bool {
    editing_map().lock().unwrap().get(k).is_some_and(|t| t.elapsed() < EDIT_TTL)
}

fn under(prefix: &str, path: &str) -> bool {
    path.len() > prefix.len() && path.starts_with(prefix) && path.as_bytes()[prefix.len()] == b'/'
}

const WATCH_SQL: &str = "SELECT w.user_id, w.path, w.paused,
    CASE WHEN w.engine IN ('vieneu', 'edge') THEN w.engine ELSE COALESCE(d.engine, 'vieneu') END
    FROM tts_watch w LEFT JOIN tts_default_engine d ON d.user_id = w.user_id";

async fn watches(s: &AppState, user: Option<Uuid>) -> Result<Vec<Watch>, sqlx::Error> {
    let rows: Vec<(Uuid, String, bool, String)> = sqlx::query_as(&format!(
        "{WATCH_SQL} WHERE $1::uuid IS NULL OR w.user_id = $1 ORDER BY w.created_at, w.path"
    ))
    .bind(user)
    .fetch_all(&s.db)
    .await?;
    Ok(rows.into_iter().map(|(user, path, paused, e)| Watch { user, path, paused, engine: engine_of(&e).into() }).collect())
}

/// File .md dưới thư mục (bảng nội dung `file_text` luôn theo kịp upload/sửa/xoá/di chuyển).
async fn md_files(s: &AppState, user: Uuid, dir: &str) -> Result<Vec<(String, String)>, sqlx::Error> {
    sqlx::query_as(
        "SELECT path, md5(body) FROM file_text WHERE user_id = $1 AND path LIKE $2
         AND (lower(path) LIKE '%.md' OR lower(path) LIKE '%.markdown') AND path NOT LIKE '%/.%'
         ORDER BY path",
    )
    .bind(user)
    .bind(format!("{}/%", like_escape(dir)))
    .fetch_all(&s.db)
    .await
}

async fn tts_post(s: &AppState, ep: &str, body: serde_json::Value, secs: u64) -> Result<reqwest::Response, String> {
    let r = s
        .http
        .post(format!("{}/{ep}", s.tts_url))
        .json(&body)
        .timeout(Duration::from_secs(secs))
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !r.status().is_success() {
        return Err(format!("{ep}: {}", r.status()));
    }
    Ok(r)
}

/// Đồng bộ danh sách file theo các thư mục đang theo dõi; file mới/đổi nội dung thì chia đoạn lại.
async fn refresh(s: &AppState, full: bool) {
    let Ok(ws) = watches(s, None).await else { return };
    // file nằm trong 2 thư mục lồng nhau: theo thư mục thêm trước
    let mut live: HashMap<FileKey, (String, String)> = HashMap::new();
    for w in &ws {
        for (p, md5) in md_files(s, w.user, &w.path).await.unwrap_or_default() {
            live.entry((w.user, p)).or_insert((md5, w.engine.clone()));
        }
    }
    let stale: Vec<(FileKey, String)> = {
        let mut sh = shared().lock().unwrap();
        sh.plans.retain(|k, _| live.contains_key(k));
        live.iter()
            .filter(|(k, (md5, eng))| full || sh.plans.get(*k).is_none_or(|p| &p.md5 != md5 || &p.engine != eng))
            .map(|(k, (_, eng))| (k.clone(), eng.clone()))
            .collect()
    };
    for (k, engine) in stale {
        let body: Option<(String, String)> = sqlx::query_as("SELECT body, md5(body) FROM file_text WHERE user_id = $1 AND path = $2")
            .bind(k.0)
            .bind(&k.1)
            .fetch_optional(&s.db)
            .await
            .ok()
            .flatten();
        let Some((body, md5)) = body else { continue };
        let r = match tts_post(s, "plan", json!({ "md": body, "engine": engine }), 120).await {
            Ok(r) => r.json::<serde_json::Value>().await.map_err(|e| e.to_string()),
            Err(e) => Err(e),
        };
        match r.and_then(|v| serde_json::from_value::<Vec<Para>>(v["paras"].clone()).map_err(|e| e.to_string())) {
            Ok(paras) => {
                shared().lock().unwrap().plans.insert(k, Plan { md5, engine, paras });
            }
            Err(e) => {
                tracing::warn!("tts auto plan {}: {e}", k.1);
                return; // service TTS lỗi: lần sau thử lại
            }
        }
    }
}

struct Job {
    file: FileKey,
    idx: usize,
    text: String,
    key: String,
    engine: String,
}

/// Đoạn chưa có mp3 kế tiếp: theo thứ tự thư mục theo dõi -> file -> đoạn;
/// bỏ thư mục đang dừng, file đang sửa, đoạn vừa hỏng.
fn pick(ws: &[Watch], failed: &HashMap<String, Instant>) -> Option<Job> {
    let sh = shared().lock().unwrap();
    for w in ws {
        let mut files: Vec<&FileKey> = sh.plans.keys().filter(|(fu, p)| *fu == w.user && under(&w.path, p)).collect();
        files.sort();
        for k in files {
            // file thuộc thư mục dừng (kể cả thư mục cha/con lồng nhau đang dừng) thì bỏ
            if is_editing(k) || ws.iter().any(|x| x.paused && x.user == k.0 && under(&x.path, &k.1)) {
                continue;
            }
            let pl = &sh.plans[k];
            for (i, p) in pl.paras.iter().enumerate() {
                if !p.done && failed.get(&p.key).is_none_or(|t| t.elapsed() > RETRY) {
                    return Some(Job { file: k.clone(), idx: i, text: p.text.clone(), key: p.key.clone(), engine: pl.engine.clone() });
                }
            }
        }
    }
    None
}

/// Vòng nền: tạo từng đoạn một (VienEU chạy CPU 1 việc/lúc), hết việc thì ngủ tới khi có thay đổi.
pub fn spawn(s: AppState) {
    tokio::spawn(async move {
        let mut last = Instant::now() - Duration::from_secs(3600);
        let mut last_full = Instant::now();
        let mut failed: HashMap<String, Instant> = HashMap::new();
        let mut fails = 0u32;
        loop {
            // cache mp3 có LRU: 6 giờ kiểm lại toàn bộ trạng thái đã có/chưa
            let full = last_full.elapsed() > Duration::from_secs(6 * 3600);
            if full || last.elapsed() > Duration::from_secs(30) {
                refresh(&s, full).await;
                last = Instant::now();
                if full {
                    last_full = last;
                }
            }
            let ws = watches(&s, None).await.unwrap_or_default();
            let Some(Job { file: k, idx: i, text, key, engine }) = pick(&ws, &failed) else {
                shared().lock().unwrap().current = None;
                tokio::select! {
                    _ = wake().notified() => {}
                    _ = tokio::time::sleep(Duration::from_secs(60)) => {}
                }
                last = Instant::now() - Duration::from_secs(3600);
                continue;
            };
            shared().lock().unwrap().current = Some((k.clone(), i));
            // reuse=false: tạo đúng engine của thư mục (bản engine kia đã có cũng không tính)
            let synth = async {
                match tts_post(&s, "synthesize", json!({ "text": text, "provider": engine, "reuse": false }), 600).await {
                    Ok(r) => r.bytes().await.is_ok(),
                    Err(e) => {
                        tracing::warn!("tts auto {} #{i}: {e}", k.1);
                        false
                    }
                }
            };
            let ok = tokio::select! {
                ok = synth => ok,
                _ = cancel().notified() => {
                    shared().lock().unwrap().current = None;
                    continue;
                }
            };
            // xác nhận đúng file cache (VienEU lỗi rớt sang edge dự phòng thì chưa tính là xong)
            let done = ok
                && match tts_post(&s, "cached", json!({ "keys": [&key] }), 30).await {
                    Ok(r) => r.json::<serde_json::Value>().await.ok().and_then(|v| v["done"][0].as_bool()).unwrap_or(false),
                    Err(_) => false,
                };
            if done {
                fails = 0;
                failed.remove(&key);
                let mut sh = shared().lock().unwrap();
                for p in sh.plans.values_mut().flat_map(|p| p.paras.iter_mut()).filter(|p| p.key == key) {
                    p.done = true;
                }
            } else {
                failed.insert(key, Instant::now());
                fails += 1;
                if fails >= 3 {
                    // service TTS/VienEU đang hỏng: nghỉ thay vì dội request
                    fails = 0;
                    shared().lock().unwrap().current = None;
                    tokio::time::sleep(RETRY).await;
                }
            }
            failed.retain(|_, t| t.elapsed() < RETRY);
        }
    });
}

#[derive(Serialize)]
pub struct WatchStat {
    path: String,
    paused: bool,
    engine: String,
    files: usize,
    /// file chưa chia đoạn xong (mới thêm)
    scanning: usize,
    editing: usize,
    total: usize,
    done: usize,
}

#[derive(Serialize)]
pub struct Status {
    watches: Vec<WatchStat>,
    /// file đang tạo của user này + đoạn thứ mấy (từ 1)
    current: Option<(String, usize)>,
    /// engine mặc định của user (nghe/tải trước file md + thư mục mới thêm)
    default_engine: String,
}

async fn default_engine(s: &AppState, user: Uuid) -> Result<String, sqlx::Error> {
    let e: Option<(String,)> = sqlx::query_as("SELECT engine FROM tts_default_engine WHERE user_id = $1").bind(user).fetch_optional(&s.db).await?;
    Ok(engine_of(e.as_ref().map_or("", |(e,)| e.as_str())).into())
}

pub async fn status(State(s): State<AppState>, user: AuthUser) -> Result<Json<Status>, AppError> {
    let mut out = vec![];
    for wt in watches(&s, Some(user.id)).await? {
        let files = md_files(&s, user.id, &wt.path).await?;
        let sh = shared().lock().unwrap();
        let mut w = WatchStat { path: wt.path, paused: wt.paused, engine: wt.engine, files: files.len(), scanning: 0, editing: 0, total: 0, done: 0 };
        for (p, md5) in files {
            let k = (user.id, p);
            match sh.plans.get(&k) {
                Some(pl) => {
                    w.total += pl.paras.len();
                    w.done += pl.paras.iter().filter(|x| x.done).count();
                    if pl.md5 != md5 || pl.engine != w.engine {
                        w.scanning += 1;
                    }
                }
                None => w.scanning += 1,
            }
            if is_editing(&k) {
                w.editing += 1;
            }
        }
        out.push(w);
    }
    let current = shared().lock().unwrap().current.as_ref().filter(|((u, _), _)| *u == user.id).map(|((_, p), i)| (p.clone(), i + 1));
    Ok(Json(Status { watches: out, current, default_engine: default_engine(&s, user.id).await? }))
}

#[derive(Deserialize)]
pub struct PathBody {
    pub path: String,
}

pub async fn add(State(s): State<AppState>, user: AuthUser, Json(b): Json<PathBody>) -> Result<Json<Status>, AppError> {
    let p = crate::ops::user_path(&b.path)?;
    // engine chốt theo mặc định lúc thêm (đổi mặc định sau không làm đổi thư mục đang chạy)
    sqlx::query("INSERT INTO tts_watch (user_id, path, created_at, engine) VALUES ($1, $2, $3, $4) ON CONFLICT DO NOTHING")
        .bind(user.id)
        .bind(&p)
        .bind(chrono::Utc::now().timestamp())
        .bind(default_engine(&s, user.id).await?)
        .execute(&s.db)
        .await?;
    wake().notify_one();
    status(State(s), user).await
}

pub async fn remove(State(s): State<AppState>, user: AuthUser, Json(b): Json<PathBody>) -> Result<Json<Status>, AppError> {
    sqlx::query("DELETE FROM tts_watch WHERE user_id = $1 AND path = $2").bind(user.id).bind(&b.path).execute(&s.db).await?;
    status(State(s), user).await
}

#[derive(Deserialize)]
pub struct PauseBody {
    pub path: String,
    pub paused: bool,
}

pub async fn pause(State(s): State<AppState>, user: AuthUser, Json(b): Json<PauseBody>) -> Result<Json<Status>, AppError> {
    let r = sqlx::query("UPDATE tts_watch SET paused = $3 WHERE user_id = $1 AND path = $2").bind(user.id).bind(&b.path).bind(b.paused).execute(&s.db).await?;
    if r.rows_affected() == 0 {
        return Err(AppError::NotFound("not watched".into()));
    }
    if b.paused {
        let busy = shared().lock().unwrap().current.as_ref().is_some_and(|((u, p), _)| *u == user.id && under(&b.path, p));
        if busy {
            cancel().notify_waiters();
        }
    } else {
        wake().notify_one();
    }
    status(State(s), user).await
}

#[derive(Deserialize)]
pub struct EngineBody {
    pub path: Option<String>,
    pub engine: String,
}

/// Đổi engine 1 thư mục (chỉ khi đang dừng) hoặc engine mặc định (không có `path`).
pub async fn set_engine(State(s): State<AppState>, user: AuthUser, Json(b): Json<EngineBody>) -> Result<Json<Status>, AppError> {
    if !matches!(b.engine.as_str(), "vieneu" | "edge") {
        return Err(AppError::BadRequest("engine must be vieneu or edge".into()));
    }
    match &b.path {
        Some(p) => {
            let r = sqlx::query("UPDATE tts_watch SET engine = $3 WHERE user_id = $1 AND path = $2 AND paused")
                .bind(user.id)
                .bind(p)
                .bind(&b.engine)
                .execute(&s.db)
                .await?;
            if r.rows_affected() == 0 {
                return Err(AppError::Conflict("pause the folder before changing its engine".into()));
            }
        }
        None => {
            sqlx::query("INSERT INTO tts_default_engine (user_id, engine) VALUES ($1, $2) ON CONFLICT (user_id) DO UPDATE SET engine = EXCLUDED.engine")
                .bind(user.id)
                .bind(&b.engine)
                .execute(&s.db)
                .await?;
        }
    }
    status(State(s), user).await
}

/// Engine mặc định cho frontend (nút nghe + tải trước file md).
pub async fn get_default(State(s): State<AppState>, user: AuthUser) -> Result<Json<serde_json::Value>, AppError> {
    Ok(Json(json!({ "engine": default_engine(&s, user.id).await? })))
}

#[derive(Deserialize)]
pub struct EditBody {
    pub path: String,
    pub on: bool,
}

/// Frontend báo nhịp mỗi ~30s khi file md đang ở chế độ sửa; `on=false` khi lưu/huỷ -> tạo TTS ngay.
pub async fn editing(user: AuthUser, Json(b): Json<EditBody>) -> Json<serde_json::Value> {
    let mut m = editing_map().lock().unwrap();
    m.retain(|_, t| t.elapsed() < EDIT_TTL);
    if b.on {
        m.insert((user.id, b.path), Instant::now());
    } else {
        m.remove(&(user.id, b.path));
        wake().notify_one();
    }
    Json(json!({ "ok": true }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn under_prefix() {
        assert!(under("Notes", "Notes/a.md"));
        assert!(!under("Notes", "Notes2/a.md"));
        assert!(!under("Notes", "Notes"));
    }
}
