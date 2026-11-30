//! TTS tự động: user chọn thư mục -> nền tạo sẵn mp3 cho từng đoạn của mọi file .md bên trong
//! (kể cả file thêm sau). Đoạn chia + key cache do service TTS tính (`/plan`) để khớp đúng
//! đoạn mà trình duyệt xin khi bấm nghe; mp3 đặt tên theo hash nội dung nên đoạn sửa thì tạo lại.
//! File đang mở chế độ sửa (frontend báo nhịp `/api/tts/editing`) thì chờ sửa xong mới tạo.
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock, atomic::{AtomicU64, Ordering}};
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
    /// ngôn ngữ đoạn (server TTS mới trả; thiếu = server cũ -> giữ hành vi auto cũ)
    #[serde(default)]
    lang: String,
}

struct Plan {
    md5: String,
    paras: Vec<Para>,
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

/// Đặt khi thêm/bỏ watch, pause/resume, đổi engine, thôi sửa: vòng nền chia đoạn lại ngay
/// thay vì chờ hết chu kỳ 30s (resume bấm là chạy tiếp).
fn refresh_flag() -> &'static std::sync::atomic::AtomicBool {
    static F: OnceLock<std::sync::atomic::AtomicBool> = OnceLock::new();
    F.get_or_init(|| std::sync::atomic::AtomicBool::new(false))
}
fn kick() {
    refresh_flag().store(true, Ordering::SeqCst);
    wake().notify_one();
}

/// Tăng mỗi khi pause/resume/xóa watch/đổi engine: vòng nền đang chờ synthesize
/// sẽ kiểm tra lại, pause giữa chừng thì bỏ request luôn (đoạn dài treo hàng phút).
fn pause_epoch() -> &'static AtomicU64 {
    static E: OnceLock<AtomicU64> = OnceLock::new();
    E.get_or_init(|| AtomicU64::new(0))
}
fn bump_epoch() {
    pause_epoch().fetch_add(1, Ordering::SeqCst);
    wake().notify_one();
}

/// Folder chứa file còn cho chạy không (bị pause/xóa watch giữa chừng -> dừng).
async fn stopped_for(s: &AppState, k: &FileKey) -> bool {
    let Ok(ws) = watches(s).await else { return false };
    let mut best: Option<&Watch> = None;
    for w in &ws {
        if w.user != k.0 || !under(&w.dir, &k.1) {
            continue;
        }
        if best.is_none_or(|b| w.dir.len() > b.dir.len()) {
            best = Some(w);
        }
    }
    match best {
        Some(w) => w.paused,
        None => true,
    }
}

fn is_editing(k: &FileKey) -> bool {
    editing_map().lock().unwrap().get(k).is_some_and(|t| t.elapsed() < EDIT_TTL)
}

fn under(prefix: &str, path: &str) -> bool {
    path.len() > prefix.len() && path.starts_with(prefix) && path.as_bytes()[prefix.len()] == b'/'
}

#[derive(Clone)]
struct Watch {
    user: Uuid,
    dir: String,
    paused: bool,
    /// engine đã chốt cho thư mục (vieneu|edge): 'auto' của folder đã quy về mặc định chung
    eff: String,
}

async fn watches(s: &AppState) -> Result<Vec<Watch>, sqlx::Error> {
    let rows: Vec<(Uuid, String, bool, String)> =
        sqlx::query_as("SELECT user_id, path, paused, engine FROM tts_watch ORDER BY created_at, path")
            .fetch_all(&s.db)
            .await?;
    let mut out = vec![];
    // gom user để đọc mặc định chung 1 lần
    let mut users: Vec<Uuid> = rows.iter().map(|r| r.0).collect();
    users.sort();
    users.dedup();
    let mut globals: HashMap<Uuid, String> = HashMap::new();
    for u in users {
        globals.insert(u, default_engine(s, u).await);
    }
    for (u, dir, paused, engine) in rows {
        let g = globals.get(&u).cloned().unwrap_or_else(|| "vieneu".to_string());
        out.push(Watch { user: u, dir, paused, eff: eff(&engine, &g) });
    }
    Ok(out)
}

/// Engine mặc định chung của user (thư mục để 'auto' thì dùng cái này).
async fn default_engine(s: &AppState, user: Uuid) -> String {
    let r: Option<(String,)> = sqlx::query_as("SELECT engine FROM tts_default_engine WHERE user_id = $1")
        .bind(user)
        .fetch_optional(&s.db)
        .await
        .ok()
        .flatten();
    match r.map(|x| x.0) {
        Some(e) if e == "edge" || e == "vieneu" => e,
        _ => "vieneu".to_string(),
    }
}

fn valid_folder_engine(e: &str) -> bool {
    e == "auto" || e == "vieneu" || e == "edge"
}

/// Quy engine folder ('auto' = theo mặc định chung) về engine cụ thể.
fn eff(folder: &str, global: &str) -> String {
    if folder == "edge" || folder == "vieneu" {
        folder.to_string()
    } else {
        global.to_string()
    }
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
/// Đổi engine không chạy lại đoạn đã lưu: đoạn cùng text đã xong (mp3 còn cache) thì giữ done.
async fn refresh(s: &AppState, full: bool) {
    let Ok(ws) = watches(s).await else { return };
    // file -> (md5, engine, độ dài dir): thư mục lồng nhau thì thư mục cụ thể nhất thắng
    let mut live: HashMap<FileKey, (String, String, usize)> = HashMap::new();
    for w in &ws {
        for (p, md5) in md_files(s, w.user, &w.dir).await.unwrap_or_default() {
            let e = live.entry((w.user, p)).or_insert((md5.clone(), w.eff.clone(), w.dir.len()));
            if w.dir.len() > e.2 {
                *e = (md5.clone(), w.eff.clone(), w.dir.len());
            }
        }
    }
    let stale: Vec<(FileKey, String)> = {
        let mut sh = shared().lock().unwrap();
        sh.plans.retain(|k, _| live.contains_key(k));
        live.iter()
            .filter(|(k, (md5, _, _))| full || sh.plans.get(*k).is_none_or(|p| p.md5 != **md5))
            .map(|(k, (_, eff, _))| (k.clone(), eff.clone()))
            .collect()
    };
    for (k, engine) in stale {
        plan_file(s, &k, &engine).await;
    }
}

struct OldPara {
    text: String,
    key: String,
    done: bool,
}

/// Chia đoạn 1 file theo engine + gộp trạng thái done với plan cũ cùng text.
async fn plan_file(s: &AppState, k: &FileKey, engine: &str) {
    let body: Option<(String, String)> = sqlx::query_as("SELECT body, md5(body) FROM file_text WHERE user_id = $1 AND path = $2")
        .bind(k.0)
        .bind(&k.1)
        .fetch_optional(&s.db)
        .await
        .ok()
        .flatten();
    let Some((body, md5)) = body else { return };
    let r = match tts_post(s, "plan", json!({ "md": body, "engine": engine }), 120).await {
        Ok(r) => r.json::<serde_json::Value>().await.map_err(|e| e.to_string()),
        Err(e) => Err(e),
    };
    let mut paras = match r.and_then(|v| serde_json::from_value::<Vec<Para>>(v["paras"].clone()).map_err(|e| e.to_string())) {
        Ok(p) => p,
        Err(e) => {
            tracing::warn!("tts auto plan {}: {e}", k.1);
            return;
        }
    };
    // Đổi engine: đoạn cùng text đã xong (mp3 cũ còn cache) thì giữ done, khỏi tạo lại.
    let old: Vec<OldPara> = {
        let sh = shared().lock().unwrap();
        sh.plans.get(k).map(|p| p.paras.iter().map(|x| OldPara { text: x.text.clone(), key: x.key.clone(), done: x.done }).collect()).unwrap_or_default()
    };
    if !old.is_empty() {
        let mut keys: Vec<String> = paras.iter().map(|p| p.key.clone()).collect();
        for o in &old {
            if o.done && !keys.iter().any(|x| x == &o.key) {
                keys.push(o.key.clone());
            }
        }
        let cached: HashMap<String, bool> = match tts_post(s, "cached", json!({ "keys": keys.clone() }), 30).await {
            Ok(r) => r.json::<serde_json::Value>().await.ok().and_then(|v| serde_json::from_value::<Vec<bool>>(v["done"].clone()).ok())
                .map(|d| keys.into_iter().zip(d).collect()).unwrap_or_default(),
            Err(_) => HashMap::new(),
        };
        if !cached.is_empty() {
            for p in paras.iter_mut() {
                if cached.get(&p.key).copied().unwrap_or(false) {
                    p.done = true;
                } else if old.iter().any(|o| o.done && o.text == p.text && cached.get(&o.key).copied().unwrap_or(false)) {
                    p.done = true;
                }
            }
        }
    }
    shared().lock().unwrap().plans.insert(k.clone(), Plan { md5, paras });
}

/// Đoạn chưa có mp3 kế tiếp: theo thứ tự thư mục theo dõi -> file -> đoạn;
/// bỏ thư mục đang pause, file đang sửa, đoạn vừa hỏng.
fn pick(ws: &[Watch], failed: &HashMap<String, Instant>) -> Option<(FileKey, usize, String, String, Option<String>)> {
    let sh = shared().lock().unwrap();
    for w in ws {
        if w.paused {
            continue;
        }
        let mut files: Vec<&FileKey> = sh.plans.keys().filter(|(fu, p)| *fu == w.user && under(&w.dir, p)).collect();
        files.sort();
        for k in files {
            if is_editing(k) {
                continue;
            }
            for (i, p) in sh.plans[k].paras.iter().enumerate() {
                if !p.done && failed.get(&p.key).is_none_or(|t| t.elapsed() > RETRY) {
                    // engine chỉ ép provider cho đoạn tiếng Việt; đoạn khác giữ auto
                    let prov = if p.lang == "vi" { Some(w.eff.clone()) } else { None };
                    return Some((k.clone(), i, p.text.clone(), p.key.clone(), prov));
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
            let forced = refresh_flag().swap(false, Ordering::SeqCst);
            if full || forced || last.elapsed() > Duration::from_secs(30) {
                refresh(&s, full).await;
                last = Instant::now();
                if full {
                    last_full = last;
                }
            }
            let ws = watches(&s).await.unwrap_or_default();
            let Some((k, i, text, key, provider)) = pick(&ws, &failed) else {
                shared().lock().unwrap().current = None;
                tokio::select! {
                    _ = wake().notified() => {}
                    _ = tokio::time::sleep(Duration::from_secs(60)) => {}
                }
                last = Instant::now() - Duration::from_secs(3600);
                continue;
            };
            shared().lock().unwrap().current = Some((k.clone(), i));
            let mut body = json!({ "text": text });
            if let Some(p) = provider {
                body["provider"] = json!(p);
            }
            // Vừa chờ synthesize vừa tick kiểm tra pause: pause giữa chừng thì
            // bỏ request luôn (đoạn dài có thể treo hàng phút), resume sẽ tạo lại.
            let mut epoch0 = pause_epoch().load(Ordering::SeqCst);
            let fut = tts_post(&s, "synthesize", body, 600);
            tokio::pin!(fut);
            let res = loop {
                tokio::select! {
                    r = &mut fut => break Some(r),
                    _ = tokio::time::sleep(Duration::from_secs(3)) => {
                        let e = pause_epoch().load(Ordering::SeqCst);
                        if e != epoch0 {
                            epoch0 = e;
                            if stopped_for(&s, &k).await {
                                tracing::info!("tts auto {} #{i}: pause giữa chừng, bỏ đoạn", k.1);
                                break None;
                            }
                        }
                    }
                }
            };
            let Some(res) = res else {
                shared().lock().unwrap().current = None;
                continue;
            };
            let ok = match res {
                Ok(r) => r.bytes().await.is_ok(),
                Err(e) => {
                    tracing::warn!("tts auto {} #{i}: {e}", k.1);
                    false
                }
            };
            // xác nhận đúng file cache (tiếng Việt rớt sang edge dự phòng thì chưa tính là xong)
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
    files: usize,
    /// file chưa chia đoạn xong (mới thêm)
    scanning: usize,
    editing: usize,
    total: usize,
    done: usize,
    paused: bool,
    /// engine folder chọn ('auto' = theo mặc định chung)
    engine: String,
}

#[derive(Serialize)]
pub struct Status {
    watches: Vec<WatchStat>,
    /// file đang tạo của user này + đoạn thứ mấy (từ 1)
    current: Option<(String, usize)>,
    /// engine mặc định chung của user
    default_engine: String,
}

pub async fn status(State(s): State<AppState>, user: AuthUser) -> Result<Json<Status>, AppError> {
    let dirs: Vec<(String, bool, String)> =
        sqlx::query_as("SELECT path, paused, engine FROM tts_watch WHERE user_id = $1 ORDER BY created_at, path")
            .bind(user.id)
            .fetch_all(&s.db)
            .await?;
    let mut out = vec![];
    for (dir, paused, engine) in dirs {
        let files = md_files(&s, user.id, &dir).await?;
        let sh = shared().lock().unwrap();
        let mut w = WatchStat { path: dir, files: files.len(), scanning: 0, editing: 0, total: 0, done: 0, paused, engine };
        for (p, md5) in files {
            let k = (user.id, p);
            match sh.plans.get(&k) {
                Some(pl) => {
                    w.total += pl.paras.len();
                    w.done += pl.paras.iter().filter(|x| x.done).count();
                    if pl.md5 != md5 {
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
    Ok(Json(Status { watches: out, current, default_engine: default_engine(&s, user.id).await }))
}

#[derive(Deserialize)]
pub struct PathBody {
    pub path: String,
}

pub async fn add(State(s): State<AppState>, user: AuthUser, Json(b): Json<PathBody>) -> Result<Json<Status>, AppError> {
    let p = crate::ops::user_path(&b.path)?;
    sqlx::query("INSERT INTO tts_watch (user_id, path, created_at) VALUES ($1, $2, $3) ON CONFLICT DO NOTHING")
        .bind(user.id)
        .bind(&p)
        .bind(chrono::Utc::now().timestamp())
        .execute(&s.db)
        .await?;
    kick();
    status(State(s), user).await
}

pub async fn remove(State(s): State<AppState>, user: AuthUser, Json(b): Json<PathBody>) -> Result<Json<Status>, AppError> {
    sqlx::query("DELETE FROM tts_watch WHERE user_id = $1 AND path = $2").bind(user.id).bind(&b.path).execute(&s.db).await?;
    // dừng luôn đoạn đang tạo dở cho thư mục vừa xóa
    bump_epoch();
    status(State(s), user).await
}

/// Bỏ plan trong bộ nhớ dưới 1 thư mục (đổi engine/mặc định -> chia đoạn lại,
/// đoạn cùng text đã lưu mp3 thì giữ done, không tạo lại).
fn drop_under(user: Uuid, dir: Option<&str>) {
    let mut sh = shared().lock().unwrap();
    sh.plans.retain(|(u, p), _| *u != user || dir.is_none_or(|d| !under(d, p)));
    if sh.current.as_ref().is_some_and(|((u, p), _)| *u == user && dir.is_none_or(|d| under(d, p))) {
        sh.current = None;
    }
}

#[derive(Deserialize)]
pub struct PauseBody {
    pub path: String,
    pub paused: bool,
}

/// Tạm dừng / tiếp tục job của 1 thư mục (mp3 đã tạo giữ nguyên).
pub async fn pause(State(s): State<AppState>, user: AuthUser, Json(b): Json<PauseBody>) -> Result<Json<Status>, AppError> {
    sqlx::query("UPDATE tts_watch SET paused = $1 WHERE user_id = $2 AND path = $3")
        .bind(b.paused)
        .bind(user.id)
        .bind(crate::ops::user_path(&b.path)?)
        .execute(&s.db)
        .await?;
    bump_epoch();
    status(State(s), user).await
}

#[derive(Deserialize)]
pub struct EngineBody {
    pub path: String,
    pub engine: String,
}

/// Đổi engine của 1 thư mục (chỉ nên gọi khi đang pause): 'auto' = theo mặc định chung.
/// Đoạn đã lưu mp3 (cùng text, file cache còn) thì giữ, không tạo lại.
pub async fn engine(State(s): State<AppState>, user: AuthUser, Json(b): Json<EngineBody>) -> Result<Json<Status>, AppError> {
    if !valid_folder_engine(&b.engine) {
        return Err(AppError::BadRequest("engine phải là auto, vieneu hoặc edge".into()));
    }
    let p = crate::ops::user_path(&b.path)?;
    sqlx::query("UPDATE tts_watch SET engine = $1 WHERE user_id = $2 AND path = $3")
        .bind(&b.engine)
        .bind(user.id)
        .bind(&p)
        .execute(&s.db)
        .await?;
    drop_under(user.id, Some(&p));
    bump_epoch();
    status(State(s), user).await
}

#[derive(Deserialize)]
pub struct DefaultBody {
    pub engine: String,
}

/// Đổi engine mặc định chung (vieneu|edge): thư mục để 'auto' sẽ dùng theo.
/// Đoạn đã lưu mp3 thì giữ, không tạo lại.
pub async fn default(State(s): State<AppState>, user: AuthUser, Json(b): Json<DefaultBody>) -> Result<Json<Status>, AppError> {
    if b.engine != "vieneu" && b.engine != "edge" {
        return Err(AppError::BadRequest("engine phải là vieneu hoặc edge".into()));
    }
    sqlx::query(
        "INSERT INTO tts_default_engine (user_id, engine) VALUES ($1, $2)
         ON CONFLICT (user_id) DO UPDATE SET engine = EXCLUDED.engine",
    )
    .bind(user.id)
    .bind(&b.engine)
    .execute(&s.db)
    .await?;
    drop_under(user.id, None);
    bump_epoch();
    status(State(s), user).await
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
        kick();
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
