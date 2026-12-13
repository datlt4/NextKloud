import { Show, createSignal, onCleanup, onMount } from "solid-js";
import { IN_PANE } from "./pane";

const MIN_W = 900; // hẹp hơn thì không chia đôi (điện thoại)
const [on, setOn] = createSignal(localStorage.getItem("nk-split") === "1");
const [wide, setWide] = createSignal(innerWidth >= MIN_W);
export const [frac, setFrac] = createSignal(Math.min(0.75, Math.max(0.25, +(localStorage.getItem("nk-split-w") || 0.5))));
export const [focused, setFocused] = createSignal<1 | 2>(1);
const paneUrl = () => `${location.origin}${location.pathname}?pane=1${location.hash}`;
const [src, setSrc] = createSignal(on() ? paneUrl() : "");

export const canSplit = () => !IN_PANE && wide();
export const splitOn = () => canSplit() && on();
export function toggleSplit() {
  const v = !on();
  if (v) setSrc(paneUrl()); // khung phải mở đúng thư mục đang xem ở khung trái
  else if (focused() === 2) {
    // Tắt chia đôi: giữ khung đang focus. Khung phải thắng thì khung trái chuyển sang đúng chỗ của nó.
    const h = document.querySelector<HTMLIFrameElement>("iframe.split-r")?.contentWindow?.location.hash;
    if (h) location.hash = h;
  }
  setOn(v);
  setFocused(1);
  localStorage.setItem("nk-split", v ? "1" : "0");
}

/** Gọi trong App: theo dõi cửa sổ rộng/hẹp và khung phụ báo đã được focus. */
export function useSplit() {
  onMount(() => {
    const r = () => setWide(innerWidth >= MIN_W);
    const m = (e: MessageEvent) => e.origin === location.origin && e.data?.nkPane === "focus" && setFocused(2);
    // Sidebar và ô tìm kiếm là chung: khi khung phải đang focus thì chuyển thao tác sang bản sao (ẩn) của chúng trong iframe.
    const OTHER = 'button, a, input';
    const SCOPES = ".side, .hdr-search-inline";
    const twin = (el: Element) => {
      const doc = document.querySelector<HTMLIFrameElement>("iframe.split-r")?.contentDocument;
      const root = el.closest(SCOPES);
      const me = el.closest(OTHER);
      if (!doc || !root || !me) return null;
      const sel = root.classList.contains("side") ? ".side" : ".hdr-search-inline";
      const i = [...root.querySelectorAll(OTHER)].indexOf(me);
      return (doc.querySelector(sel)?.querySelectorAll(OTHER)[i] as HTMLElement | undefined) ?? null;
    };
    const fwd = (e: Event) => {
      if (!splitOn() || focused() !== 2 || !(e.target as Element).closest?.(SCOPES)) return;
      const o = twin(e.target as Element);
      if (!o) return;
      e.preventDefault();
      e.stopImmediatePropagation();
      if (e.type === "click") o.click();
      else {
        (o as HTMLInputElement).value = (e.target as HTMLInputElement).value;
        o.dispatchEvent(new Event("input", { bubbles: true }));
      }
    };
    // Sidebar hiện mục đang mở của khung được focus (khung phải: lấy theo bản sao trong iframe)
    const mirror = () => {
      const side = document.querySelector(".side");
      if (!side) return;
      const two = splitOn() && focused() === 2;
      side.classList.toggle("mir", two);
      const doc = document.querySelector<HTMLIFrameElement>("iframe.split-r")?.contentDocument;
      const mine = side.querySelectorAll(".nav");
      const theirs = two ? doc?.querySelectorAll(".side .nav") : null;
      mine.forEach((n, i) => n.classList.toggle("mir-on", !!theirs?.[i]?.classList.contains("active")));
    };
    const tick = setInterval(mirror, 250);
    addEventListener("click", fwd, true);
    addEventListener("input", fwd, true);
    addEventListener("resize", r);
    addEventListener("message", m);
    onCleanup(() => {
      clearInterval(tick);
      removeEventListener("click", fwd, true);
      removeEventListener("input", fwd, true);
      removeEventListener("resize", r);
      removeEventListener("message", m);
    });
  });
}

/** Thanh kéo + khung phải (iframe cùng app, chỉ hiện vùng nội dung). `box` là vùng chứa cả hai khung. */
export function SplitRight(props: { box: () => HTMLElement }) {
  const drag = (e: PointerEvent) => {
    const bar = e.currentTarget as HTMLElement;
    bar.setPointerCapture(e.pointerId);
    const move = (m: PointerEvent) => {
      const b = props.box().getBoundingClientRect();
      setFrac(Math.min(0.75, Math.max(0.25, (m.clientX - b.left) / b.width)));
    };
    const up = () => {
      bar.removeEventListener("pointermove", move);
      bar.removeEventListener("pointerup", up);
      localStorage.setItem("nk-split-w", String(frac()));
    };
    bar.addEventListener("pointermove", move);
    bar.addEventListener("pointerup", up);
  };
  return (
    <Show when={splitOn()}>
      <div class="split-bar" onPointerDown={drag} />
      <iframe class="split-r" classList={{ focus: focused() === 2 }} src={src()} title="Pane 2" />
    </Show>
  );
}
