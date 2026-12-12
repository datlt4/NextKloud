import { Show, createSignal, onCleanup, onMount } from "solid-js";
import App from "./App";
import { IN_PANE } from "./pane";

const MIN_W = 900; // hẹp hơn thì không chia đôi (điện thoại)
const [on, setOn] = createSignal(localStorage.getItem("nk-split") === "1");
const [wide, setWide] = createSignal(innerWidth >= MIN_W);
const [frac, setFrac] = createSignal(Math.min(0.75, Math.max(0.25, +(localStorage.getItem("nk-split-w") || 0.5))));
const paneUrl = () => `${location.origin}${location.pathname}?pane=1${location.hash}`;
const [src, setSrc] = createSignal(on() ? paneUrl() : "");

export const canSplit = () => !IN_PANE && wide();
export const splitOn = () => canSplit() && on();
export function toggleSplit() {
  const v = !on();
  if (v) setSrc(paneUrl()); // khung phải mở đúng thư mục đang xem ở khung trái
  setOn(v);
  localStorage.setItem("nk-split", v ? "1" : "0");
}

export default function Root() {
  let box!: HTMLDivElement;
  onMount(() => {
    const r = () => setWide(innerWidth >= MIN_W);
    addEventListener("resize", r);
    onCleanup(() => removeEventListener("resize", r));
  });
  const drag = (e: PointerEvent) => {
    const bar = e.currentTarget as HTMLElement;
    bar.setPointerCapture(e.pointerId);
    const move = (m: PointerEvent) => {
      const b = box.getBoundingClientRect();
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
    <div class="split" ref={box}>
      <div class="split-l" style={splitOn() ? { flex: "none", width: `${frac() * 100}%` } : undefined}>
        <App />
      </div>
      <Show when={splitOn()}>
        <div class="split-bar" onPointerDown={drag} title="⟷" />
        <iframe class="split-r" src={src()} title="Pane 2" />
      </Show>
    </div>
  );
}
