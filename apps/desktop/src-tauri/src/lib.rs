mod proxy;
mod sync;

use rand::RngCore;
use tauri::State;

struct ProxyState {
    proxy: proxy::Proxy,
    /// Base URL và task đang phục vụ; thay mới khi listener đã chết (iOS sau khi bị treo).
    live: tokio::sync::Mutex<(String, tauri::async_runtime::JoinHandle<()>)>,
}

/// Trỏ proxy tới server; trả base URL mà UI phải dùng thay địa chỉ server (đổi khi listener cũ đã chết).
#[tauri::command]
async fn set_server(state: State<'_, ProxyState>, url: String, headers: Option<String>) -> Result<String, String> {
    *state.proxy.target.write().unwrap() = Some(url);
    *state.proxy.headers.write().unwrap() = proxy::parse_headers(&headers.unwrap_or_default());
    let mut live = state.live.lock().await;
    if !proxy::alive(&live.0).await {
        live.1.abort();
        *live = proxy::start(state.proxy.clone()).map_err(|e| e.to_string())?;
    }
    Ok(live.0.clone())
}

const COOKIE_FILE: &str = "pangolin-cookie.txt";

/// Đăng nhập Pangolin bằng PIN ngay trong app: cửa sổ chính đi tới server (Pangolin hiện trang PIN),
/// khi về lại đúng server thì đọc cookie phiên, giao cho proxy cục bộ gắn vào mọi request rồi quay về app.
#[tauri::command]
async fn pangolin_login(app: tauri::AppHandle, state: State<'_, ProxyState>, url: String) -> Result<(), String> {
    use tauri::Manager;
    let target: tauri::Url = url.trim().trim_end_matches('/').parse().map_err(|e: <tauri::Url as std::str::FromStr>::Err| e.to_string())?;
    let host = target.host_str().ok_or("địa chỉ server không hợp lệ")?.to_string();
    let w = app.get_webview_window("main").ok_or("không có cửa sổ chính")?;
    let orig = w.url().map_err(|e| e.to_string())?;
    let cookie = state.proxy.cookie.clone();
    let file = app.path().app_data_dir().ok().map(|d| d.join(COOKIE_FILE));
    w.navigate(target.clone()).map_err(|e| e.to_string())?;
    // nút ✕ nổi trên trang Pangolin để huỷ (không có nút Back trên iOS)
    let cancel = format!(
        "(()=>{{if(document.getElementById('nk-x')||!document.body)return;const b=document.createElement('button');b.id='nk-x';b.textContent='X';b.style.cssText='position:fixed;top:12px;right:12px;z-index:2147483647;width:40px;height:40px;border-radius:50%;border:0;background:rgba(0,0,0,.6);color:#fff;font-size:18px';b.onclick=()=>{{location.href='{}'}};document.body.appendChild(b)}})()",
        orig.as_str().replace('\'', "%27")
    );
    tauri::async_runtime::spawn(async move {
        for _ in 0..300 {
            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
            let Ok(cur) = w.url() else { continue };
            if cur.host_str() == orig.host_str() && cur.scheme() == orig.scheme() {
                return; // đã quay về app (huỷ)
            }
            let _ = w.eval(&cancel);
            if cur.host_str() == Some(host.as_str()) {
                if let Ok(cs) = w.cookies_for_url(target.clone()) {
                    if !cs.is_empty() {
                        let s = cs.iter().map(|c| format!("{}={}", c.name(), c.value())).collect::<Vec<_>>().join("; ");
                        if let Some(f) = &file {
                            if let Some(d) = f.parent() {
                                let _ = std::fs::create_dir_all(d);
                            }
                            let _ = std::fs::write(f, &s);
                        }
                        *cookie.write().unwrap() = s;
                        let _ = w.navigate(orig);
                        return;
                    }
                }
            }
        }
        let _ = w.navigate(orig);
    });
    Ok(())
}

/// iOS: WKWebView mặc định tự trừ safe-area khỏi vùng nội dung (innerHeight = màn hình - tai thỏ - vạch home,
/// dải đen dưới đáy) cho tới khi xoay máy. Đặt `Never` để trang phủ kín; CSS tự chừa chỗ bằng env(safe-area-inset-*).
/// Thử vài lần vì layout đầu tiên chưa xong.
#[cfg(target_os = "ios")]
fn fix_ios_insets(app: tauri::AppHandle) {
    use objc2::runtime::AnyObject;
    tauri::async_runtime::spawn(async move {
        use tauri::Manager;
        for ms in [150u64, 600, 1500] {
            tokio::time::sleep(std::time::Duration::from_millis(ms)).await;
            let Some(w) = app.get_webview_window("main") else { continue };
            let _ = w.with_webview(|wv| unsafe {
                let v = wv.inner() as *mut AnyObject;
                let sv: *mut AnyObject = objc2::msg_send![v, scrollView];
                if sv.is_null() {
                    return;
                }
                // UIScrollViewContentInsetAdjustmentNever = 2
                let () = objc2::msg_send![sv, setContentInsetAdjustmentBehavior: 2isize];
                let () = objc2::msg_send![v, setNeedsLayout];
            });
        }
    });
}

fn secret() -> String {
    let mut b = [0u8; 16];
    rand::thread_rng().fill_bytes(&mut b);
    b.iter().map(|x| format!("{x:02x}")).collect()
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // iOS không có stderr: ghi lý do panic ra Documents/nk-panic.txt để đọc lại khi app crash
    #[cfg(mobile)]
    std::panic::set_hook(Box::new(|i| {
        if let Ok(h) = std::env::var("HOME") {
            let _ = std::fs::write(format!("{h}/Documents/nk-panic.txt"), i.to_string());
        }
    }));
    let b = tauri::Builder::default().setup(|app| {
        use tauri::Manager;
        let proxy = proxy::Proxy::new(secret());
        let live = proxy::start(proxy.clone())?;
        if let Ok(d) = app.path().app_data_dir() {
            if let Ok(c) = std::fs::read_to_string(d.join(COOKIE_FILE)) {
                *proxy.cookie.write().unwrap() = c.trim().to_string();
            }
        }
        app.manage(ProxyState { proxy, live: tokio::sync::Mutex::new(live) });
        #[cfg(desktop)]
        sync::start(app.handle())?;
        #[cfg(target_os = "ios")]
        fix_ios_insets(app.handle().clone());
        Ok(())
    });
    #[cfg(desktop)]
    let b = b
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .invoke_handler(tauri::generate_handler![
            set_server,
            pangolin_login,
            sync::sync_auth,
            sync::sync_get,
            sync::sync_add,
            sync::sync_remove,
            sync::sync_pause,
            sync::sync_now
        ]);
    #[cfg(mobile)]
    let b = b.invoke_handler(tauri::generate_handler![set_server, pangolin_login]);
    b.run(tauri::generate_context!()).expect("error while running NextKloud");
}
