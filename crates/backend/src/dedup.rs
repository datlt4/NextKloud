//! Upload bỏ qua file đã có: server tự tính sha256 mọi file (nền), client hash trước khi gửi rồi hỏi
//! `/api/files/dedup`. Trùng nội dung + cùng path -> bỏ qua; khác path -> chép phía server (không tải lại).
//! Hash chỉ do server tính (client chỉ hỏi), và chỉ dò trong file của chính user.
use std::sync::OnceLock;
use std::time::Duration;

use axum::{Json, extract::State};
use futures::StreamExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::state::{AppError, AppState, AuthUser};

fn wake() -> &'static tokio::sync::Notify {
    static W: OnceLock<tokio::sync::Notify> = OnceLock::new();
    W.get_or_init(tokio::sync::Notify::new)
}

/// Báo worker có file mới cần hash (sau upload).
pub fn poke() {
    wake().notify_one();
}

async fn hash_object(s: &AppState, user: Uuid, path: &str, size: u64) -> Result<String, String> {
    let key = s.store.key(user, path).map_err(|e| e.to_string())?;
    let mut h = Sha256::new();
    if size > 0 {
        let mut st = s
            .store
            .op
            .reader_with(&key)
            .chunk(4 * 1024 * 1024)
            .await
            .map_err(|e| e.to_string())?
            .into_bytes_stream(0..size)
            .await
            .map_err(|e| e.to_string())?;
        while let Some(b) = st.next().await {
            h.update(b.map_err(|e| e.to_string())?);
        }
    }
    Ok(crate::office::hex_of(&h.finalize()))
}

/// Hash + lưu sha cho 1 file (bỏ kết quả nếu file bị ghi đè trong lúc hash). Trả sha đã tính.
async fn hash_and_store(s: &AppState, user: Uuid, path: &str, size: i64, modified: i64) -> String {
    let sha = match hash_object(s, user, path, size.max(0) as u64).await {
        Ok(h) => h,
        Err(e) => {
            tracing::warn!("dedup hash {path}: {e}");
            "-".into() // không đọc được (mất object): khỏi thử lại tới khi file được ghi lại
        }
    };
    let _ = sqlx::query(
        "UPDATE files SET sha256 = $5 WHERE user_id = $1 AND path = $2 AND size = $3 AND modified = $4 AND sha256 IS NULL",
    )
    .bind(user)
    .bind(path)
    .bind(size)
    .bind(modified)
    .bind(&sha)
    .execute(&s.db)
    .await;
    sha
}

/// Worker nền: hash file chưa có sha256 (mới upload trước, file cũ lần lượt sau).
pub fn spawn(s: AppState) {
    tokio::spawn(async move {
        loop {
            let rows: Vec<(Uuid, String, i64, i64)> = sqlx::query_as(
                "SELECT user_id, path, size, modified FROM files WHERE sha256 IS NULL AND NOT is_dir
                 ORDER BY modified DESC LIMIT 200",
            )
            .fetch_all(&s.db)
            .await
            .unwrap_or_default();
            if rows.is_empty() {
                tokio::select! {
                    _ = wake().notified() => {}
                    _ = tokio::time::sleep(Duration::from_secs(300)) => {}
                }
                continue;
            }
            for (u, p, size, m) in rows {
                hash_and_store(&s, u, &p, size, m).await;
            }
        }
    });
}

#[derive(Deserialize)]
pub struct DedupBody {
    pub path: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Serialize, Debug, PartialEq)]
#[serde(rename_all = "lowercase", tag = "status")]
pub enum Dedup {
    /// đúng file này đã có ở đúng chỗ
    Same,
    /// đã chép từ file cùng nội dung khác tên/chỗ
    Copied { from: String },
    /// không có: upload bình thường
    None,
}

pub async fn check(State(s): State<AppState>, user: AuthUser, Json(b): Json<DedupBody>) -> Result<Json<Dedup>, AppError> {
    let p = crate::ops::user_path(&b.path)?;
    let sha = b.sha256.to_ascii_lowercase();
    if sha.len() != 64 || !sha.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err(AppError::BadRequest("bad sha256".into()));
    }
    let here: Option<(bool, i64, i64, Option<String>)> = sqlx::query_as("SELECT is_dir, size, modified, sha256 FROM files WHERE user_id = $1 AND path = $2")
        .bind(user.id)
        .bind(&p)
        .fetch_optional(&s.db)
        .await?;
    if let Some((is_dir, size, m, h)) = here {
        // worker nền chưa tới file này: hash ngay (đọc trên server nhanh hơn upload lại)
        let h = match h {
            None if !is_dir && size as u64 == b.size => Some(hash_and_store(&s, user.id, &p, size, m).await),
            h => h,
        };
        let same = !is_dir && size as u64 == b.size && h.as_deref() == Some(sha.as_str());
        // đích đã có file khác nội dung: để upload ghi đè như thường (có lưu phiên bản cũ)
        return Ok(Json(if same { Dedup::Same } else { Dedup::None }));
    }
    let name = p.rsplit('/').next().unwrap_or(&p);
    // đã hash trùng trước, rồi tới file cùng dung lượng chưa hash (ưu tiên cùng tên; hash ngay tối đa 3 file)
    let cands: Vec<(String, i64, Option<String>)> = sqlx::query_as(
        "SELECT path, modified, sha256 FROM files WHERE user_id = $1 AND size = $3 AND NOT is_dir AND path NOT LIKE '.%'
           AND (sha256 = $2 OR sha256 IS NULL)
         ORDER BY (sha256 = $2) IS TRUE DESC, (name = $4) DESC, modified DESC LIMIT 4",
    )
    .bind(user.id)
    .bind(&sha)
    .bind(b.size as i64)
    .bind(name)
    .fetch_all(&s.db)
    .await?;
    let mut from = None;
    for (cp, m, h) in cands {
        let h = match h {
            Some(h) => h,
            None => hash_and_store(&s, user.id, &cp, b.size as i64, m).await,
        };
        if h == sha {
            from = Some(cp);
            break;
        }
    }
    let Some(from) = from else { return Ok(Json(Dedup::None)) };
    crate::ops::copy_path(&s.db, &s.store, user.id, &from, &p).await?;
    sqlx::query("UPDATE files SET sha256 = $3 WHERE user_id = $1 AND path = $2").bind(user.id).bind(&p).bind(&sha).execute(&s.db).await?;
    Ok(Json(Dedup::Copied { from }))
}
