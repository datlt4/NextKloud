// Khung phụ của chế độ chia đôi: iframe cùng nguồn, mượn cầu IPC của cửa sổ cha (Tauri chỉ chèn vào khung chính).
export const IN_PANE = window.top !== window.self && new URLSearchParams(location.search).has("pane");
if (IN_PANE) {
  const w = window as any, p = window.parent as any;
  try {
    if (!w.__TAURI_INTERNALS__ && p.__TAURI_INTERNALS__) {
      w.__TAURI_INTERNALS__ = p.__TAURI_INTERNALS__;
      w.__TAURI__ = p.__TAURI__;
    }
  } catch {}
  document.documentElement.classList.add("pane2");
  // Báo khung cha: khung này đang được focus (để vẽ viền nổi bật)
  const tell = () => window.parent.postMessage({ nkPane: "focus" }, location.origin);
  addEventListener("pointerdown", tell, true);
  addEventListener("focusin", tell, true);
}
