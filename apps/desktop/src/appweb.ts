// Chế độ "mở bằng web" trong app: webview đi thẳng tới server (qua cổng PIN của Pangolin) và chạy như bản web.
const tauri = !!(window as any).__TAURI_INTERNALS__;
const topFrame = window.top === window.self;
const q = new URLSearchParams(location.search);

// Phía web (sau khi đã mở từ app): nhớ địa chỉ app để có nút quay về.
if (!tauri && q.get("nkapp")) {
  localStorage.setItem("nk-app-origin", q.get("nkapp")!);
  history.replaceState(null, "", location.pathname + location.hash);
}
/** Địa chỉ app đã mở trang web này (null = web thường). */
export const appOrigin = () => (tauri ? null : localStorage.getItem("nk-app-origin"));
export const backToApp = () => {
  const o = appOrigin();
  if (o) location.href = `${o}/?exitweb=1`;
};

const go = (server: string) => (location.href = `${server.replace(/\/+$/, "")}/?nkapp=${encodeURIComponent(location.origin)}`);
/** Phía app: bấm nút trên màn hình đăng nhập. */
export const openWebMode = (server: string) => {
  localStorage.setItem("nk-server", server);
  localStorage.setItem("nk-web-mode", "1");
  go(server);
};
/** Phía app lúc khởi động: đang ở chế độ web và server với tới được thì chuyển luôn; true = đang chuyển trang. */
export async function autoWeb(): Promise<boolean> {
  if (!tauri || !topFrame) return false;
  if (q.has("exitweb")) {
    localStorage.removeItem("nk-web-mode");
    history.replaceState(null, "", location.pathname + location.hash);
    return false;
  }
  const s = localStorage.getItem("nk-server");
  if (!localStorage.getItem("nk-web-mode") || !s) return false;
  try {
    await fetch(`${s.replace(/\/+$/, "")}/api/health`, { mode: "no-cors", signal: AbortSignal.timeout(4000) });
  } catch {
    return false; // không với tới server: ở lại màn hình đăng nhập của app
  }
  go(s);
  return true;
}
