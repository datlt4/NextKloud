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
  setOn(v);
  setFocused(1);
  localStorage.setItem("nk-split", v ? "1" : "0");
}

/** Gọi trong App: theo dõi cửa sổ rộng/hẹp và khung phụ báo đã được focus. */
export function useSplit() {
  onMount(() => {
    const r = () => setWide(innerWidth >= MIN_W);
    const m = (e: MessageEvent) => e.origin === location.origin && e.data?.nkPane === "focus" && setFocused(2);
    addEventListener("resize", r);
    addEventListener("message", m);
    onCleanup(() => { removeEventListener("resize", r); removeEventListener("message", m); });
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
