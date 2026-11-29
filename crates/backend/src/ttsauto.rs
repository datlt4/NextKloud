//! TTS tự động: user chọn thư mục -> nền tạo sẵn mp3 cho từng đoạn của mọi file .md bên trong
//! (kể cả file thêm sau). Đoạn chia + key cache do service TTS tính (`/plan`) để khớp đúng
//! đoạn mà trình duyệt xin khi bấm nghe; mp3 đặt tên theo hash nội dung nên đoạn sửa thì tạo lại.
//! File đang mở chế độ sửa (frontend báo nhịp `/api/tts/editing`) thì chờ sửa xong mới tạo.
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

fn is_editing(k: &FileKey) -> bool {
    editing_map().lock().unwrap().get(k).is_some_and(|t| t.elapsed() < EDIT_TTL)
}

fn under(prefix: &str, path: &str) -> bool {
    path.len() > prefix.len() && path.starts_with(prefix) && path.as_bytes()[prefix.len()] == b'/'
}

async fn watches(s: &AppState) -> Result<Vec<(Uuid, String)>, sqlx::Error> {
    sqlx::query_as("SELECT user_id, path FROM tts_watch ORDER BY created_at, path").fetch_all(&s.db).await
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
    let Ok(ws) = watches(s).await else { return };
    let mut live: HashMap<FileKey, String> = HashMap::new();
    for (u, dir) in &ws {
        for (p, md5) in md_files(s, *u, dir).await.unwrap_or_default() {
            live.insert((*u, p), md5);
        }
    }
    let stale: Vec<FileKey> = {
        let mut sh = shared().lock().unwrap();
        sh.plans.retain(|k, _| live.contains_key(k));
        live.iter()
            .filter(|(k, md5)| full || sh.plans.get(*k).is_none_or(|p| &p.md5 != *md5))
            .map(|(k, _)| k.clone())
            .collect()
    };
    for k in stale {
        let body: Option<(String, String)> = sqlx::query_as("SELECT body, md5(body) FROM file_text WHERE user_id = $1 AND path = $2")
            .bind(k.0)
            .bind(&k.1)
            .fetch_optional(&s.db)
            .await
            .ok()
            .flatten();
        let Some((body, md5)) = body else { continue };
        let r = match tts_post(s, "plan", json!({ "md": body }), 120).await {
            Ok(r) => r.json::<serde_json::Value>().await.map_err(|e| e.to_string()),
            Err(e) => Err(e),
        };
        match r.and_then(|v| serde_json::from_value::<Vec<Para>>(v["paras"].clone()).map_err(|e| e.to_string())) {
            Ok(paras) => {
                shared().lock().unwrap().plans.insert(k, Plan { md5, paras });
            }
            Err(e) => {
                tracing::warn!("tts auto plan {}: {e}", k.1);
                return; // service TTS lỗi: lần sau thử lại
            }
        }
    }
}

/// Đoạn chưa có mp3 kế tiếp: theo thứ tự thư mục theo dõi -> file -> đoạn; bỏ file đang sửa + đoạn vừa hỏng.
fn pick(ws: &[(Uuid, String)], failed: &HashMap<String, Instant>) -> Option<(FileKey, usize, String, String)> {
    let sh = shared().lock().unwrap();
    for (u, dir) in ws {
        let mut files: Vec<&FileKey> = sh.plans.keys().filter(|(fu, p)| fu == u && under(dir, p)).collect();
        files.sort();
        for k in files {
            if is_editing(k) {
                continue;
            }
            for (i, p) in sh.plans[k].paras.iter().enumerate() {
                if !p.done && failed.get(&p.key).is_none_or(|t| t.elapsed() > RETRY) {
                    return Some((k.clone(), i, p.text.clone(), p.key.clone()));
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
            let ws = watches(&s).await.unwrap_or_default();
            let Some((k, i, text, key)) = pick(&ws, &failed) else {
                shared().lock().unwrap().current = None;
                tokio::select! {
                    _ = wake().notified() => {}
                    _ = tokio::time::sleep(Duration::from_secs(60)) => {}
                }
                last = Instant::now() - Duration::from_secs(3600);
                continue;
            };
            shared().lock().unwrap().current = Some((k.clone(), i));
            let ok = match tts_post(&s, "synthesize", json!({ "text": text }), 600).await {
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
}

#[derive(Serialize)]
pub struct Status {
    watches: Vec<WatchStat>,
    /// file đang tạo của user này + đoạn thứ mấy (từ 1)
    current: Option<(String, usize)>,
}

pub async fn status(State(s): State<AppState>, user: AuthUser) -> Result<Json<Status>, AppError> {
    let dirs: Vec<(String,)> = sqlx::query_as("SELECT path FROM tts_watch WHERE user_id = $1 ORDER BY created_at, path")
        .bind(user.id)
        .fetch_all(&s.db)
        .await?;
    let mut out = vec![];
    for (dir,) in dirs {
        let files = md_files(&s, user.id, &dir).await?;
        let sh = shared().lock().unwrap();
        let mut w = WatchStat { path: dir, files: files.len(), scanning: 0, editing: 0, total: 0, done: 0 };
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
    Ok(Json(Status { watches: out, current }))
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
    wake().notify_one();
    status(State(s), user).await
}

pub async fn remove(State(s): State<AppState>, user: AuthUser, Json(b): Json<PathBody>) -> Result<Json<Status>, AppError> {
    sqlx::query("DELETE FROM tts_watch WHERE user_id = $1 AND path = $2").bind(user.id).bind(&b.path).execute(&s.db).await?;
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
