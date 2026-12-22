import { Show, createResource, createSignal } from "solid-js";
import { api } from "../api";

/** Xem nhanh file text/code (< 500KB, quá thì cắt + gợi ý tải). HTML: mặc định render trong iframe sandbox. */
export default function TextView(props: { path: string }) {
  const [text] = createResource(() => props.path, (p) => api.readText(p));
  const isHtml = () => /\.html?$/i.test(props.path);
  const [src, setSrc] = createSignal(false);
  return (
    <div class="code-view">
      <Show when={text.error}><p class="err">Không đọc được: {String((text.error as any)?.message ?? text.error)}</p></Show>
      <Show when={text()}>
        {(t) => (
          <>
            <Show when={isHtml()}>
              <div class="html-bar">
                <button class="btn ghost sm" classList={{ active: !src() }} onClick={() => setSrc(false)}>Xem</button>
                <button class="btn ghost sm" classList={{ active: src() }} onClick={() => setSrc(true)}>Mã nguồn</button>
              </div>
            </Show>
            <Show when={isHtml() && !src()} fallback={
              <>
                <pre>{t().length > 500_000 ? t().slice(0, 500_000) : t()}</pre>
                <Show when={t().length > 500_000}>
                  <p class="muted sm">File quá lớn, chỉ hiện 500KB đầu — hãy tải về để xem đầy đủ.</p>
                </Show>
              </>
            }>
              {/* script chạy được nhưng origin mờ (không allow-same-origin): không đọc được token đăng nhập */}
              <iframe class="html-frame" sandbox="allow-scripts allow-popups allow-forms allow-modals" srcdoc={t()} />
            </Show>
          </>
        )}
      </Show>
      <Show when={text.loading}><p class="muted">Đang tải…</p></Show>
    </div>
  );
}
