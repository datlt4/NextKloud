//! TTS tự động: user chọn thư mục -> nền tạo sẵn mp3 cho từng đoạn của mọi file .md bên trong
//! (kể cả file thêm sau). Đoạn chia + key cache do service TTS tính (`/plan`) để khớp đúng
//! đoạn mà trình duyệt xin khi bấm nghe; mp3 đặt tên theo hash nội dung nên đoạn sửa thì tạo lại.
//! File đang mở chế độ sửa (frontend báo nhịp `/api/tts/editing`) thì chờ sửa xong mới tạo.
//! Mỗi thư mục tạm dừng/tiếp tục được và có engine riêng (vieneu|vifast|zerotts|edge, chỉ đổi khi đang dừng).
use std::collections::{HashMap, VecDeque};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use axum::{Json, extract::State};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::task::{AbortHandle, JoinSet};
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

/// Thư mục theo dõi; engine đã quy về vieneu|vifast|zerotts|edge ('auto' = engine mặc định của user).
struct Watch {
    user: Uuid,
    path: String,
    paused: bool,
    engine: String,
}

#[derive(Default)]
struct Shared {
    plans: HashMap<FileKey, Plan>,
    /// đoạn đang tạo, theo key cache
    running: HashMap<String, Run>,
    /// đoạn vừa tạo xong (lúc xong, file) trong RATE_WIN: tính tốc độ đoạn/phút
    done_log: VecDeque<(Instant, FileKey)>,
}

const RATE_WIN: Duration = Duration::from_secs(600);

struct Run {
    file: FileKey,
    idx: usize,
    engine: String,
    abort: AbortHandle,
}

/// Số đoạn tạo cùng lúc (ViFast chia nhiều máy, edge/google qua mạng).
const PAR: usize = 4;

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

fn engine_of(e: &str) -> &'static str {
    match e {
        "edge" => "edge",
        "vifast" => "vifast",
        "zerotts" => "zerotts",
        _ => "vieneu",
    }
}

fn is_editing(k: &FileKey) -> bool {
    editing_map().lock().unwrap().get(k).is_some_and(|t| t.elapsed() < EDIT_TTL)
}

fn under(prefix: &str, path: &str) -> bool {
    path.len() > prefix.len() && path.starts_with(prefix) && path.as_bytes()[prefix.len()] == b'/'
}

const WATCH_SQL: &str = "SELECT w.user_id, w.path, w.paused,
    CASE WHEN w.engine IN ('vieneu', 'vifast', 'zerotts', 'edge') THEN w.engine ELSE COALESCE(d.engine, 'vieneu') END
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
    let mut replanned = 0usize;
    let mut lost = 0usize; // đoạn từng xong nay mất: md5/engine giữ nguyên mà done giảm (cache bị prune)
    let mut changed = 0usize; // file đổi nội dung/engine
    for (k, engine) in stale {
        let body: Option<(String, String)> = sqlx::query_as("SELECT body, md5(body) FROM file_text WHERE user_id = $1 AND path = $2")
            .bind(k.0)
            .bind(&k.1)
            .fetch_optional(&s.db)
            .await
            .ok()
            .flatten();
        let Some((body, md5)) = body else { continue };
        // Giữ trạng thái cũ để phân biệt mất đoạn do prune với đổi nội dung.
        let old = shared().lock().unwrap().plans.get(&k).map(|p| (p.md5.clone(), p.engine.clone(), p.paras.iter().filter(|x| x.done).count()));
        let r = match tts_post(s, "plan", json!({ "md": body, "engine": engine }), 120).await {
            Ok(r) => r.json::<serde_json::Value>().await.map_err(|e| e.to_string()),
            Err(e) => Err(e),
        };
        match r.and_then(|v| serde_json::from_value::<Vec<Para>>(v["paras"].clone()).map_err(|e| e.to_string())) {
            Ok(paras) => {
                let new_done = paras.iter().filter(|x| x.done).count();
                match old {
                    Some((omd5, oeng, odone)) if omd5 == md5 && oeng == engine => {
                        lost += odone.saturating_sub(new_done);
                    }
                    Some(_) => changed += 1,
                    None => {}
                }
                replanned += 1;
                shared().lock().unwrap().plans.insert(k, Plan { md5, engine, paras });
            }
            Err(e) => {
                tracing::warn!("tts auto plan {}: {e}", k.1);
                if full && replanned > 0 {
                    tracing::warn!("tts auto full refresh (dở dang): {replanned} file, mất {lost} đoạn đã xong (cache bị prune?), {changed} file đổi nội dung/engine");
                }
                return; // service TTS lỗi: lần sau thử lại
            }
        }
    }
    if full && replanned > 0 {
        tracing::warn!("tts auto full refresh: {replanned} file, mất {lost} đoạn đã xong (cache bị prune?), {changed} file đổi nội dung/engine");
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
/// bỏ thư mục đang dừng, file đang sửa, đoạn vừa hỏng, đoạn đang tạo.
fn pick(sh: &Shared, ws: &[Watch], failed: &HashMap<String, Instant>) -> Option<Job> {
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
                if !p.done && !sh.running.contains_key(&p.key) && failed.get(&p.key).is_none_or(|t| t.elapsed() > RETRY) {
                    return Some(Job { file: k.clone(), idx: i, text: p.text.clone(), key: p.key.clone(), engine: pl.engine.clone() });
                }
            }
        }
    }
    None
}

/// Tạo 1 đoạn rồi xác nhận đúng file cache (VienEU/ViFast lỗi rớt sang edge dự phòng thì chưa tính là xong).
async fn synth_one(s: &AppState, j: &Job) -> bool {
    // reuse=false: tạo đúng engine của thư mục (bản engine khác đã có cũng không tính)
    if let Err(e) = tts_post(s, "synthesize", json!({ "text": j.text, "provider": j.engine, "reuse": false }), 600).await {
        tracing::warn!("tts auto {} #{}: {e}", j.file.1, j.idx);
        return false;
    }
    match tts_post(s, "cached", json!({ "keys": [&j.key] }), 30).await {
        Ok(r) => r.json::<serde_json::Value>().await.ok().and_then(|v| v["done"][0].as_bool()).unwrap_or(false),
        Err(_) => false,
    }
}

/// Vòng nền: tạo song song tối đa PAR đoạn (VienEU chạy CPU 1 việc/lúc nên đi 1 mình),
/// hết việc thì ngủ tới khi có thay đổi.
pub fn spawn(s: AppState) {
    tokio::spawn(async move {
        let mut last = Instant::now() - Duration::from_secs(3600);
        let mut last_full = Instant::now();
        let mut failed: HashMap<String, Instant> = HashMap::new();
        let mut fails = 0u32;
        let mut set: JoinSet<(String, bool)> = JoinSet::new();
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
            {
                let mut sh = shared().lock().unwrap();
                while sh.running.len() < PAR && !sh.running.values().any(|r| r.engine == "vieneu") {
                    let Some(j) = pick(&sh, &ws, &failed) else { break };
                    if j.engine == "vieneu" && !sh.running.is_empty() {
                        break;
                    }
                    let s2 = s.clone();
                    let (key, file, idx, engine) = (j.key.clone(), j.file.clone(), j.idx, j.engine.clone());
                    let abort = set.spawn(async move {
                        let ok = synth_one(&s2, &j).await;
                        (j.key, ok)
                    });
                    sh.running.insert(key, Run { file, idx, engine, abort });
                }
            }
            if set.is_empty() {
                tokio::select! {
                    _ = wake().notified() => {}
                    _ = tokio::time::sleep(Duration::from_secs(60)) => {}
                }
                last = Instant::now() - Duration::from_secs(3600);
                continue;
            }
            let r = tokio::select! {
                r = set.join_next() => r,
                // tiếp tục thư mục / sửa xong: nạp thêm việc vào chỗ trống
                _ = wake().notified() => continue,
            };
            // Err = bị huỷ (tạm dừng thư mục): pause đã gỡ khỏi `running`
            let Some(Ok((key, ok))) = r else { continue };
            let run = shared().lock().unwrap().running.remove(&key);
            if ok {
                fails = 0;
                failed.remove(&key);
                let mut sh = shared().lock().unwrap();
                if let Some(run) = run {
                    sh.done_log.push_back((Instant::now(), run.file));
                }
                while sh.done_log.front().is_some_and(|(t, _)| t.elapsed() > RATE_WIN) {
                    sh.done_log.pop_front();
                }
                for p in sh.plans.values_mut().flat_map(|p| p.paras.iter_mut()).filter(|p| p.key == key) {
                    p.done = true;
                }
            } else {
                failed.insert(key, Instant::now());
                fails += 1;
                if fails >= 3 {
                    // service TTS đang hỏng: nghỉ thay vì dội request
                    fails = 0;
                    set.abort_all();
                    while set.join_next().await.is_some() {}
                    shared().lock().unwrap().running.clear();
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
    /// tốc độ gần đây (đoạn/phút, 10 phút gần nhất); 0 = chưa đủ số liệu
    rate: f64,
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
        let mut w = WatchStat { path: wt.path, paused: wt.paused, engine: wt.engine, files: files.len(), scanning: 0, editing: 0, total: 0, done: 0, rate: 0.0 };
        let recent: Vec<Instant> =
            sh.done_log.iter().filter(|(t, (u, p))| t.elapsed() <= RATE_WIN && *u == user.id && under(&w.path, p)).map(|(t, _)| *t).collect();
        if recent.len() >= 2 {
            // chia cho khoảng từ đoạn đầu (trong cửa sổ) tới giờ: mới chạy cũng không bị thấp
            let span = recent[0].elapsed().as_secs_f64().max(10.0);
            w.rate = recent.len() as f64 * 60.0 / span;
        }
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
    let current = shared().lock().unwrap().running.values().filter(|r| r.file.0 == user.id).map(|r| (r.file.1.clone(), r.idx + 1)).min();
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
        // bỏ ngang các đoạn đang tạo của thư mục này
        shared().lock().unwrap().running.retain(|_, r| {
            let hit = r.file.0 == user.id && under(&b.path, &r.file.1);
            if hit {
                r.abort.abort();
            }
            !hit
        });
    } else {
        wake().notify_one();
    }
    status(State(s), user).await
}

/// Tạo lại toàn bộ thư mục (chỉ khi đang dừng): xoá mp3 đã tạo theo engine của thư mục, đánh dấu chưa xong.
pub async fn regen(State(s): State<AppState>, user: AuthUser, Json(b): Json<PathBody>) -> Result<Json<Status>, AppError> {
    let paused: Option<(bool,)> = sqlx::query_as("SELECT paused FROM tts_watch WHERE user_id = $1 AND path = $2")
        .bind(user.id)
        .bind(&b.path)
        .fetch_optional(&s.db)
        .await?;
    match paused {
        None => return Err(AppError::NotFound("not watched".into())),
        Some((false,)) => return Err(AppError::Conflict("pause the folder before regenerating".into())),
        _ => {}
    }
    let keys: Vec<String> = {
        let sh = shared().lock().unwrap();
        sh.plans
            .iter()
            .filter(|((u, p), _)| *u == user.id && under(&b.path, p))
            .flat_map(|(_, pl)| pl.paras.iter().filter(|x| x.done).map(|x| x.key.clone()))
            .collect()
    };
    for chunk in keys.chunks(2000) {
        tts_post(&s, "forget", json!({ "keys": chunk }), 120).await.map_err(AppError::Internal)?;
    }
    for ((u, p), pl) in shared().lock().unwrap().plans.iter_mut() {
        if *u == user.id && under(&b.path, p) {
            pl.paras.iter_mut().for_each(|x| x.done = false);
        }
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
    if !matches!(b.engine.as_str(), "vieneu" | "vifast" | "zerotts" | "edge") {
        return Err(AppError::BadRequest("engine must be vieneu, vifast, zerotts or edge".into()));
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
