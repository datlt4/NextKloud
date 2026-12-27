//! Thư mục markdown (Obsidian) -> site MkDocs nằm cạnh (`<tên>-mkdocs`) + phục vụ site đó cho iframe.
//! Build do service `docker/mkdocs` làm (MKDOCS_URL): backend gửi tar (md + ảnh được tham chiếu + manifest),
//! nhận tar site đã build rồi ghi vào store như file thường.
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use axum::{
    Json,
    body::Body,
    extract::{Path, State},
    http::{StatusCode, header},
    response::Response,
};
use serde::Deserialize;
use uuid::Uuid;

use crate::{
    files::{StoreError, clean_path},
    fulltext, index,
    jobs::{self, Progress},
    ops,
    quota::Quota,
    shares,
    state::{AppError, AppState, AuthUser, load_user},
};

pub const SUFFIX: &str = "-mkdocs";
const MAX_SRC: u64 = 300 << 20;
const MAX_MD: i64 = 5 << 20;
const IMG_EXT: [&str; 8] = ["png", "jpg", "jpeg", "gif", "webp", "avif", "bmp", "svg"];

fn is_img(p: &str) -> bool {
    let p = p.split(['#', '?']).next().unwrap_or("");
    p.contains('.') && p.rsplit('.').next().is_some_and(|e| IMG_EXT.contains(&e.to_ascii_lowercase().as_str()))
}

fn pdecode(s: &str) -> String {
    let b = s.as_bytes();
    let mut o = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Some(v) = std::str::from_utf8(&b[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok()) {
                o.push(v);
                i += 3;
                continue;
            }
        }
        o.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&o).into_owned()
}

/// Mọi tham chiếu ảnh trong md: `![[x.png|..]]`, `[[x.png]]`, `![](x.png)`. Key trùng với cách service Python tra.
fn raw_refs(md: &str) -> Vec<String> {
    let mut v = vec![];
    let mut i = 0;
    while let Some(p) = md[i..].find("[[") {
        let s = i + p + 2;
        let Some(e) = md[s..].find("]]") else { break };
        let t = md[s..s + e].split('|').next().unwrap_or("").split('#').next().unwrap_or("").trim();
        if is_img(t) {
            v.push(t.to_string());
        }
        i = s + e + 2;
    }
    let mut i = 0;
    while let Some(p) = md[i..].find("](") {
        let s = i + p + 2;
        let e = md[s..].find(')').map_or(md.len(), |x| s + x);
        let inner = md[s..e].trim();
        let t = match inner.strip_prefix('<') {
            Some(x) => x.split('>').next().unwrap_or(""),
            None => inner.split_whitespace().next().unwrap_or(""),
        };
        if !t.contains("://") && !t.starts_with("data:") && is_img(&pdecode(t)) {
            v.push(t.to_string());
        }
        i = e.max(s);
    }
    v
}

fn join_norm(dir: &str, rel: &str) -> Option<String> {
    let mut out: Vec<&str> = if rel.starts_with('/') { vec![] } else { dir.split('/').filter(|x| !x.is_empty()).collect() };
    for seg in rel.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                out.pop()?;
            }
            s => out.push(s),
        }
    }
    Some(out.join("/"))
}

struct Idx {
    root: String,
    set: HashSet<String>,
    by_name: HashMap<String, Vec<String>>,
}

impl Idx {
    fn new(root: &str, files: impl IntoIterator<Item = String>) -> Self {
        let (mut set, mut by_name) = (HashSet::new(), HashMap::<String, Vec<String>>::new());
        for p in files {
            by_name.entry(p.rsplit('/').next().unwrap_or("").to_string()).or_default().push(p.clone());
            set.insert(p);
        }
        Self { root: root.to_string(), set, by_name }
    }

    /// Đường dẫn thật của ảnh `raw` được nhắc trong note `md`: tương đối note -> tương đối gốc vault -> theo tên file (gần note nhất).
    fn resolve(&self, md: &str, raw: &str) -> Option<String> {
        let dir = md.rsplit_once('/').map_or("", |x| x.0);
        for c in [raw.to_string(), pdecode(raw)] {
            let c = c.split(['#', '?']).next().unwrap_or("").to_string();
            for base in [dir, self.root.as_str()] {
                if let Some(p) = join_norm(base, &c) {
                    if self.set.contains(&p) {
                        return Some(p);
                    }
                }
            }
            let name = c.rsplit('/').next().unwrap_or("");
            if let Some(list) = self.by_name.get(name) {
                let d: Vec<&str> = dir.split('/').collect();
                let dist = |p: &String| {
                    let q: Vec<&str> = p.rsplit_once('/').map_or("", |x| x.0).split('/').collect();
                    let common = d.iter().zip(&q).take_while(|(a, b)| a == b).count();
                    (d.len() - common + q.len() - common, p.len())
                };
                return list.iter().min_by_key(|p| dist(p)).cloned();
            }
        }
        None
    }
}

#[derive(Deserialize)]
pub struct PathBody {
    pub path: String,
    #[serde(default)]
    pub owner: Option<Uuid>,
}

fn ierr(e: impl std::fmt::Display) -> AppError {
    AppError::Internal(e.to_string())
}

/// POST /api/mkdocs/build {path, owner?} -> {job, dest}. Thư mục của mình: `<cha>/<tên>-mkdocs`; thư mục được chia sẻ: `MkDocs/<tên>-mkdocs` ở kho của mình.
pub async fn build(State(s): State<AppState>, user: AuthUser, Json(b): Json<PathBody>) -> Result<Json<serde_json::Value>, AppError> {
    let p = ops::user_path(&b.path)?;
    if p.ends_with(SUFFIX) {
        return Err(AppError::BadRequest("đây đã là bản MkDocs".into()));
    }
    if std::env::var("MKDOCS_URL").is_err() {
        return Err(AppError::BadRequest("MkDocs chưa được cấu hình trên server (MKDOCS_URL)".into()));
    }
    let oid = shares::resolve(&s.db, user.id, b.owner, &p, false).await?;
    if ops::kind(&s.db, oid, &p).await? != Some(true) {
        return Err(AppError::NotFound("không phải thư mục".into()));
    }
    let dest = if oid == user.id { format!("{p}{SUFFIX}") } else { format!("MkDocs/{}{SUFFIX}", p.rsplit('/').next().unwrap_or(&p)) };
    let (me, d2) = (user.id, dest.clone());
    let job = jobs::spawn(me, move |prog| async move { do_build(s, me, oid, p, d2, prog).await });
    Ok(Json(serde_json::json!({ "job": job, "dest": dest })))
}

async fn read(s: &AppState, oid: Uuid, path: &str) -> Result<Vec<u8>, AppError> {
    let key = s.store.key(oid, path)?;
    Ok(s.store.op.read(&key).await.map_err(StoreError::from)?.to_vec())
}

async fn do_build(s: AppState, me: Uuid, oid: Uuid, p: String, dest: String, prog: Arc<Progress>) -> Result<u64, AppError> {
    // gốc tra ảnh: vault chứa thư mục (có .obsidian) hoặc chính thư mục
    let ol = fulltext::outline(&s.db, oid, &format!("{p}/_")).await?.filter(|o| o.root.is_empty() || p == o.root || p.starts_with(&format!("{}/", o.root)));
    let (scope, assets): (String, Vec<String>) = match ol {
        Some(o) => (o.root, o.assets),
        None => {
            let rows: Vec<(String,)> = sqlx::query_as("SELECT path FROM files WHERE user_id = $1 AND NOT is_dir AND path LIKE $2 AND path NOT LIKE '%/.%'")
                .bind(oid)
                .bind(format!("{}/%", index::like_escape(&p)))
                .fetch_all(&s.db)
                .await?;
            (p.clone(), rows.into_iter().map(|r| r.0).collect())
        }
    };
    let idx = Idx::new(&scope, assets.into_iter().filter(|a| is_img(a)));
    let mds: Vec<(String, i64)> = sqlx::query_as(
        "SELECT path, size FROM files WHERE user_id = $1 AND NOT is_dir AND path LIKE $2
         AND (lower(path) LIKE '%.md' OR lower(path) LIKE '%.markdown') AND path NOT LIKE '%/.%' ORDER BY path LIMIT 20001",
    )
    .bind(oid)
    .bind(format!("{}/%", index::like_escape(&p)))
    .fetch_all(&s.db)
    .await?;
    if mds.is_empty() {
        return Err(AppError::BadRequest("thư mục không có file markdown".into()));
    }
    if mds.len() > 20000 {
        return Err(AppError::BadRequest("quá nhiều file markdown (>20.000)".into()));
    }
    prog.set_total(mds.len() as u64);
    let rel = |x: &str| -> String { if scope.is_empty() { x.to_string() } else { x.strip_prefix(&format!("{scope}/")).unwrap_or(x).to_string() } };
    let mut tar = tar::Builder::new(Vec::new());
    let add = |tar: &mut tar::Builder<Vec<u8>>, name: &str, data: &[u8]| -> Result<(), AppError> {
        let mut h = tar::Header::new_gnu();
        h.set_size(data.len() as u64);
        h.set_mode(0o644);
        tar.append_data(&mut h, name, data).map_err(ierr)
    };
    let mut refs: HashMap<String, HashMap<String, String>> = HashMap::new();
    let mut need: HashSet<String> = HashSet::new();
    let mut total = 0u64;
    for (path, size) in &mds {
        if *size > MAX_MD {
            continue;
        }
        let data = read(&s, oid, path).await?;
        total += data.len() as u64;
        let text = String::from_utf8_lossy(&data);
        let mut m = HashMap::new();
        for raw in raw_refs(&text) {
            if let Some(a) = idx.resolve(path, &raw) {
                need.insert(a.clone());
                m.insert(raw, rel(&a));
            }
        }
        if !m.is_empty() {
            refs.insert(rel(path), m);
        }
        add(&mut tar, &format!("src/{}", rel(path)), &data)?;
        prog.tick();
    }
    for a in &need {
        let data = read(&s, oid, a).await?;
        total += data.len() as u64;
        if total > MAX_SRC {
            return Err(AppError::BadRequest("quá lớn (>300MB md + ảnh được dùng), chọn thư mục nhỏ hơn".into()));
        }
        add(&mut tar, &format!("src/{}", rel(a)), &data)?;
    }
    let title = p.rsplit('/').next().unwrap_or(&p).to_string();
    let man = serde_json::json!({ "title": title, "root": if p == scope { String::new() } else { rel(&p) }, "refs": refs });
    add(&mut tar, "manifest.json", man.to_string().as_bytes())?;
    let body = tar.into_inner().map_err(ierr)?;

    let url = std::env::var("MKDOCS_URL").map_err(ierr)?;
    let resp = s
        .http
        .post(format!("{}/build", url.trim_end_matches('/')))
        .timeout(Duration::from_secs(1800))
        .body(body)
        .send()
        .await
        .map_err(|e| AppError::Internal(format!("không gọi được service MkDocs: {e}")))?;
    if !resp.status().is_success() {
        let t = resp.text().await.unwrap_or_default();
        return Err(AppError::Internal(format!("MkDocs build lỗi: {}", t.chars().take(600).collect::<String>())));
    }
    let bytes = resp.bytes().await.map_err(ierr)?;

    let dir = s.store.staging.join(format!("mkdocs-{}", Uuid::new_v4()));
    let d2 = dir.clone();
    let list: Vec<String> = tokio::task::spawn_blocking(move || -> Result<Vec<String>, String> {
        std::fs::create_dir_all(&d2).map_err(|e| e.to_string())?;
        let mut ar = tar::Archive::new(std::io::Cursor::new(bytes));
        let mut out = vec![];
        for e in ar.entries().map_err(|e| e.to_string())? {
            let mut e = e.map_err(|e| e.to_string())?;
            if !e.header().entry_type().is_file() {
                continue;
            }
            let name = e.path().map_err(|e| e.to_string())?.to_string_lossy().into_owned();
            if e.unpack_in(&d2).map_err(|e| e.to_string())? {
                out.push(name);
            }
        }
        Ok(out)
    })
    .await
    .map_err(ierr)?
    .map_err(AppError::Internal)?;

    let prefix = format!("{dest}/");
    let have: Vec<(String,)> = sqlx::query_as("SELECT path FROM files WHERE user_id = $1 AND NOT is_dir AND path LIKE $2")
        .bind(me)
        .bind(format!("{}%", index::like_escape(&prefix)))
        .fetch_all(&s.db)
        .await?;
    let keep: HashSet<&str> = list.iter().map(String::as_str).collect();
    let del: Vec<String> = have.into_iter().map(|(x,)| x[prefix.len()..].to_string()).filter(|x| !keep.contains(x.as_str())).collect();
    let row = load_user(&s.db, me).await?;
    let mut q = Quota::new(row.quota_limit.max(0) as u64, row.quota_used.max(0) as u64);
    let res = crate::git::apply(&s.db, &s.store, me, &prefix, &dir, &list, &del, chrono::Utc::now().timestamp(), &mut q).await;
    let delta = q.used_bytes as i64 - row.quota_used;
    sqlx::query("UPDATE users SET quota_used = GREATEST(0, quota_used + $1) WHERE id = $2").bind(delta).bind(me).execute(&s.db).await?;
    let _ = std::fs::remove_dir_all(&dir);
    res.map_err(AppError::Internal)?;
    Ok(list.len() as u64)
}

/// POST /api/mkdocs/open {path, owner?} -> {url}: URL (token trong đường dẫn, sống 12 giờ) để nhúng vào iframe.
pub async fn open(State(s): State<AppState>, user: AuthUser, Json(b): Json<PathBody>) -> Result<Json<serde_json::Value>, AppError> {
    let p = ops::user_path(&b.path)?;
    let oid = shares::resolve(&s.db, user.id, b.owner, &p, false).await?;
    s.store.stat(oid, &format!("{p}/index.html")).await?;
    let tok = crate::auth::create_site_token(oid, &p, &s.enc).map_err(AppError::Internal)?;
    Ok(Json(serde_json::json!({ "url": format!("/api/site/{tok}/index.html") })))
}

fn ctype(path: &str) -> &'static str {
    match path.rsplit('.').next().unwrap_or("").to_ascii_lowercase().as_str() {
        "xml" => "application/xml",
        "txt" => "text/plain; charset=utf-8",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "bmp" => "image/bmp",
        "map" => "application/json",
        _ => crate::routes::content_type(path),
    }
}

/// Chỉ cho script/style/font của chính site: nội dung md người dùng không chèn được script (site chung origin với app).
const CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob: https:; font-src 'self' data:; connect-src 'self'; worker-src 'self' blob:; media-src 'self' blob:; base-uri 'self'; form-action 'none'";

/// GET /api/site/:tok/*rest — file của site MkDocs đã build (token cấp bởi `open`).
pub async fn site(State(s): State<AppState>, Path((tok, rest)): Path<(String, String)>) -> Result<Response, AppError> {
    let c = crate::auth::verify_site_token(&tok, &s.dec).map_err(AppError::Auth)?;
    let rel = clean_path(&rest)?;
    let mut full = if rel.is_empty() { c.root.clone() } else { format!("{}/{}", c.root, rel) };
    if rest.is_empty() || rest.ends_with('/') {
        full.push_str("/index.html");
    }
    if ops::is_reserved(&full) {
        return Err(AppError::Forbidden("reserved path".into()));
    }
    let key = s.store.key(c.sub, &full)?;
    let data = s.store.op.read(&key).await.map_err(StoreError::from)?.to_vec();
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, ctype(&full))
        .header(header::CONTENT_SECURITY_POLICY, CSP)
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
        .header(header::CACHE_CONTROL, "private, max-age=600")
        .body(Body::from(data))
        .map_err(ierr)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refs_and_resolve() {
        let md = "a ![[att/x y.png|300]] [[note]] [[#^id|f]] ![](../att/z%20w.jpg \"t\") ![u](http://h/a.png) [l](<att/q q.gif>)";
        assert_eq!(raw_refs(md), vec!["att/x y.png", "../att/z%20w.jpg", "att/q q.gif"]);
        let idx = Idx::new("V", ["V/att/x y.png", "V/att/z w.jpg", "V/att/q q.gif", "V/other/n.png"].map(String::from));
        assert_eq!(idx.resolve("V/a/b.md", "att/x y.png").as_deref(), Some("V/att/x y.png"));
        assert_eq!(idx.resolve("V/a/b.md", "../att/z%20w.jpg").as_deref(), Some("V/att/z w.jpg"));
        assert_eq!(idx.resolve("V/a/b.md", "n.png").as_deref(), Some("V/other/n.png"));
        assert_eq!(idx.resolve("V/a/b.md", "nope.png"), None);
    }
}
