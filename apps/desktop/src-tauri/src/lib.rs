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
async fn set_server(state: State<'_, ProxyState>, url: String) -> Result<String, String> {
    *state.proxy.target.write().unwrap() = Some(url);
    let mut live = state.live.lock().await;
    if !proxy::alive(&live.0).await {
        live.1.abort();
        *live = proxy::start(state.proxy.clone()).map_err(|e| e.to_string())?;
    }
    Ok(live.0.clone())
}

/// iOS: lúc khởi động khung WebView thấp hơn màn hình đúng bằng safe-area trên+dưới (dải đen dưới đáy)
/// cho tới khi xoay máy. Ép khung phủ cả cửa sổ; thử vài lần vì layout đầu tiên chưa xong.
#[cfg(target_os = "ios")]
fn fix_ios_frame(app: tauri::AppHandle) {
    use objc2::{encode::{Encode, Encoding}, runtime::AnyObject};
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Rect([f64; 4]);
    unsafe impl Encode for Rect {
        const ENCODING: Encoding = Encoding::Struct(
            "CGRect",
            &[Encoding::Struct("CGPoint", &[Encoding::Double, Encoding::Double]), Encoding::Struct("CGSize", &[Encoding::Double, Encoding::Double])],
        );
    }
    tauri::async_runtime::spawn(async move {
        use tauri::Manager;
        for ms in [150u64, 600, 1500] {
            tokio::time::sleep(std::time::Duration::from_millis(ms)).await;
            let Some(w) = app.get_webview_window("main") else { continue };
            let _ = w.with_webview(|wv| unsafe {
                let v = wv.inner() as *mut AnyObject;
                let sup: *mut AnyObject = objc2::msg_send![v, superview];
                let win: *mut AnyObject = objc2::msg_send![v, window];
                if sup.is_null() || win.is_null() {
                    return;
                }
                let wb: Rect = objc2::msg_send![win, bounds];
                let r: Rect = objc2::msg_send![win, convertRect: wb, toView: sup];
                let () = objc2::msg_send![v, setFrame: r];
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
        app.manage(ProxyState { proxy, live: tokio::sync::Mutex::new(live) });
        #[cfg(desktop)]
        sync::start(app.handle())?;
        #[cfg(target_os = "ios")]
        fix_ios_frame(app.handle().clone());
        Ok(())
    });
    #[cfg(desktop)]
    let b = b
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .invoke_handler(tauri::generate_handler![
            set_server,
            sync::sync_auth,
            sync::sync_get,
            sync::sync_add,
            sync::sync_remove,
            sync::sync_pause,
            sync::sync_now
        ]);
    #[cfg(mobile)]
    let b = b.invoke_handler(tauri::generate_handler![set_server]);
    b.run(tauri::generate_context!()).expect("error while running NextKloud");
}
