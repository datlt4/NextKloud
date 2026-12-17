//! Proxy cục bộ cho iOS: trang tauri:// bị WebKit chặn server http thường (mixed content),
//! còn http://127.0.0.1 thì được. Mọi request đi qua http://127.0.0.1:<port>/<secret>/... rồi chuyển tiếp (stream 2 chiều).
use axum::{
    body::Body,
    extract::{Request, State},
    http::{header, HeaderMap, HeaderName, HeaderValue, Method, StatusCode},
    response::{IntoResponse, Response},
    Router,
};
use std::sync::{Arc, RwLock};

#[derive(Clone)]
pub struct Proxy {
    pub target: Arc<RwLock<Option<String>>>,
    /// Đoạn path đầu ngẫu nhiên: app khác trên máy không mượn được proxy.
    pub secret: String,
    /// Header cố định gắn vào mọi request tới server (vd token của Pangolin).
    pub headers: Arc<RwLock<Vec<(HeaderName, HeaderValue)>>>,
    /// Cookie phiên Pangolin lấy được sau khi nhập PIN (dạng "a=b; c=d").
    pub cookie: Arc<RwLock<String>>,
    client: reqwest::Client,
}

const HOP: &[&str] = &["connection", "keep-alive", "proxy-connection", "transfer-encoding", "upgrade", "te", "trailer", "host"];

fn ct_eq(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}

/// CORS chỉ cho webview của app (tauri/loopback), không cho trang web lạ.
fn cors(req_h: &HeaderMap, h: &mut HeaderMap) {
    let origin = req_h.get(header::ORIGIN).and_then(|o| o.to_str().ok()).unwrap_or("");
    let host = origin.split_once("://").map(|(s, r)| (s, r.split(['/', '?', ':']).next().unwrap_or("")));
    let ok = matches!(host, Some(("tauri" | "capacitor" | "ionic", "localhost")) | Some(("http" | "https", "tauri.localhost" | "127.0.0.1" | "localhost")));
    if ok {
        if let Ok(v) = HeaderValue::from_str(origin) {
            h.insert(HeaderName::from_static("access-control-allow-origin"), v);
        }
        h.insert(header::VARY, HeaderValue::from_static("Origin"));
    }
    // WebKit không coi `*` là gồm Authorization: phản chiếu đúng header client xin.
    let allow = req_h.get("access-control-request-headers").cloned().unwrap_or(HeaderValue::from_static("authorization, content-type, range"));
    h.insert(HeaderName::from_static("access-control-allow-headers"), allow);
    h.insert(HeaderName::from_static("access-control-allow-methods"), HeaderValue::from_static("GET, POST, PUT, PATCH, DELETE, OPTIONS"));
}

impl Proxy {
    pub fn new(secret: String) -> Self {
        // reqwest dùng rustls không kèm provider: cài ring (cho server https)
        let _ = rustls::crypto::ring::default_provider().install_default();
        let b = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none());
        // Android: bộ xác thực của hệ thống cần JNI chưa khởi tạo -> dùng CA đóng gói sẵn
        #[cfg(target_os = "android")]
        let b = {
            let roots = rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
            b.use_preconfigured_tls(rustls::ClientConfig::builder().with_root_certificates(roots).with_no_client_auth())
        };
        let client = b.build().expect("http client");
        Self { target: Arc::new(RwLock::new(None)), secret, headers: Arc::new(RwLock::new(Vec::new())), cookie: Arc::new(RwLock::new(String::new())), client }
    }

    fn router(self) -> Router {
        Router::new().fallback(forward).with_state(self)
    }
}

async fn forward(State(p): State<Proxy>, req: Request) -> Response {
    let req_h = req.headers().clone();
    let mut res = if req.method() == Method::OPTIONS {
        StatusCode::NO_CONTENT.into_response()
    } else {
        handle(&p, req).await.unwrap_or_else(|e| (StatusCode::BAD_GATEWAY, e).into_response())
    };
    cors(&req_h, res.headers_mut());
    res
}

async fn handle(p: &Proxy, req: Request) -> Result<Response, String> {
    let pq = req.uri().path_and_query().map(|x| x.as_str()).unwrap_or("/");
    let seg = pq.strip_prefix('/').and_then(|s| s.split(['/', '?']).next()).unwrap_or("");
    if !ct_eq(seg, &p.secret) {
        return Err("forbidden".into());
    }
    let rest = &pq[1 + seg.len()..];
    if !(rest.is_empty() || rest.starts_with('/') || rest.starts_with('?')) {
        return Err("forbidden".into());
    }
    let Some(base) = p.target.read().unwrap().clone() else { return Err("no server selected".into()) };
    let url = format!("{}{}", base.trim_end_matches('/'), rest);

    let (parts, body) = req.into_parts();
    let mut rb = p.client.request(parts.method.clone(), url);
    for (k, v) in parts.headers.iter().filter(|(k, _)| !HOP.contains(&k.as_str()) && *k != header::ORIGIN && *k != header::REFERER) {
        rb = rb.header(k, v);
    }
    for (k, v) in p.headers.read().unwrap().iter() {
        rb = rb.header(k, v);
    }
    if let Ok(c) = HeaderValue::from_str(&p.cookie.read().unwrap()) {
        if !c.is_empty() {
            rb = rb.header(header::COOKIE, c);
        }
    }
    if !matches!(parts.method, Method::GET | Method::HEAD) {
        rb = rb.body(reqwest::Body::wrap_stream(body.into_data_stream()));
    }
    let up = rb.send().await.map_err(|e| e.to_string())?;
    let mut res = Response::builder().status(up.status().as_u16());
    for (k, v) in up.headers().iter().filter(|(k, _)| !HOP.contains(&k.as_str()) && !k.as_str().starts_with("access-control-")) {
        res = res.header(k.as_str(), v.as_bytes());
    }
    res.body(Body::from_stream(up.bytes_stream())).map_err(|e| e.to_string())
}

/// Đọc các dòng "Tên: giá trị"; dòng trống hoặc sai định dạng thì bỏ qua.
pub fn parse_headers(text: &str) -> Vec<(HeaderName, HeaderValue)> {
    text.lines()
        .filter_map(|l| {
            let (k, v) = l.split_once(':')?;
            Some((HeaderName::from_bytes(k.trim().as_bytes()).ok()?, HeaderValue::from_str(v.trim()).ok()?))
        })
        .collect()
}

/// Bind 127.0.0.1 cổng trống; trả base URL và task phục vụ.
pub fn start(p: Proxy) -> std::io::Result<(String, tauri::async_runtime::JoinHandle<()>)> {
    let std = std::net::TcpListener::bind("127.0.0.1:0")?;
    std.set_nonblocking(true)?;
    let base = format!("http://{}/{}", std.local_addr()?, p.secret);
    let task = tauri::async_runtime::spawn(async move {
        let listener = tokio::net::TcpListener::from_std(std).expect("tokio listener");
        let _ = axum::serve(listener, p.router()).await;
    });
    Ok((base, task))
}

/// iOS thu hồi socket đang nghe của app bị treo: kiểm tra proxy còn trả lời không.
pub async fn alive(base: &str) -> bool {
    let r = reqwest::Client::new().request(Method::OPTIONS, format!("{base}/")).timeout(std::time::Duration::from_secs(1)).send().await;
    matches!(r, Ok(r) if r.status() == StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::routing::{get, post};

    #[test]
    fn parses_header_lines() {
        let h = parse_headers("P-Access-Token-Id: abc\n\nbad line\n P-Access-Token :  x:y \n");
        assert_eq!(h.len(), 2);
        assert_eq!(h[0].1, "abc");
        assert_eq!(h[1].1, "x:y");
    }

    #[tokio::test]
    async fn forwards_range_body_and_cors() {
        let up = Router::new()
            .route("/api/x", get(|h: HeaderMap| async move {
                let r = h.get(header::RANGE).and_then(|v| v.to_str().ok()).unwrap_or("-").to_owned();
                (StatusCode::PARTIAL_CONTENT, [(header::CONTENT_RANGE, "bytes 0-1/10")], r).into_response()
            }))
            .route("/api/echo", post(|b: String| async move { b }));
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let up_url = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, up).await.unwrap() });

        let p = Proxy::new("abc".into());
        *p.target.write().unwrap() = Some(up_url);
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, p.router()).await.unwrap() });

        let c = reqwest::Client::new();
        let r = c.get(format!("{base}/abc/api/x")).header("Range", "bytes=0-1").header("Origin", "tauri://localhost").send().await.unwrap();
        assert_eq!(r.status(), 206);
        assert_eq!(r.headers()["access-control-allow-origin"], "tauri://localhost");
        assert_eq!(r.text().await.unwrap(), "bytes=0-1");
        assert_eq!(c.post(format!("{base}/abc/api/echo")).body("hello").send().await.unwrap().text().await.unwrap(), "hello");
        let r = c.get(format!("{base}/abc/api/x")).header("Origin", "https://evil.example").send().await.unwrap();
        assert!(!r.headers().contains_key("access-control-allow-origin"));
        assert_eq!(c.get(format!("{base}/nope/api/x")).send().await.unwrap().status(), 502);
    }

    #[tokio::test]
    #[ignore]
    async fn live_https_with_headers() {
        let p = Proxy::new("abc".into());
        *p.target.write().unwrap() = Some(std::env::var("NK_URL").unwrap());
        *p.headers.write().unwrap() = parse_headers(&std::env::var("NK_HDR").unwrap());
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, p.router()).await.unwrap() });
        let r = reqwest::Client::new().get(format!("{base}/abc/api/config")).send().await.unwrap();
        let st = r.status();
        println!("{st} {}", r.text().await.unwrap());
        assert_eq!(st, 200);
    }

    #[test]
    fn alive_until_stopped() {
        let (base, task) = start(Proxy::new("abc".into())).unwrap();
        tauri::async_runtime::block_on(async {
            assert!(alive(&base).await);
            task.abort();
            let _ = task.await;
            assert!(!alive(&base).await);
        });
    }
}
