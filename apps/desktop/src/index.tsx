import { render } from "solid-js/web";
import "./pathroute";
import "./pane";
import "./style.css";
import "./sanitize";
import App from "./App";
import { syncServerProxy } from "./api";

// Không bao giờ zoom cả trang web: Ctrl/⌘+lăn chuột, Ctrl/⌘ +/-/0, chụm 2 ngón.
// Viewer ảnh/PDF tự bắt các cử chỉ này để zoom riêng đối tượng đang xem.
document.addEventListener("wheel", (e) => (e.ctrlKey || e.metaKey) && e.preventDefault(), { passive: false });
document.addEventListener("keydown", (e) => (e.ctrlKey || e.metaKey) && ["+", "=", "-", "0"].includes(e.key) && e.preventDefault());
document.addEventListener("touchmove", (e) => e.touches.length > 1 && e.preventDefault(), { passive: false });
for (const g of ["gesturestart", "gesturechange"]) document.addEventListener(g, (e) => e.preventDefault());

// Android: WebView co lại khi bàn phím mở nhưng không tự cuộn ô đang nhập vào vùng nhìn thấy
if (/Android/.test(navigator.userAgent)) {
  document.documentElement.classList.add("android");
  const show = () => {
    const a = document.activeElement;
    if (a instanceof HTMLInputElement || a instanceof HTMLTextAreaElement) a.scrollIntoView({ block: "center", behavior: "smooth" });
  };
  window.addEventListener("resize", () => setTimeout(show, 50));
  document.addEventListener("focusin", () => setTimeout(show, 350));
}

// iOS: proxy phải sẵn sàng trước khi App gọi server lần đầu
syncServerProxy().catch(() => {}).finally(() => render(() => <App />, document.getElementById("root")!));
