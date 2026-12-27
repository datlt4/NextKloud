import { Show, createSignal, onCleanup, onMount } from "solid-js";
import { onEsc, inField } from "../esc";
import { api, token } from "../api";
import { ui } from "../background";
import { Icon } from "../icons";
import { t } from "../i18n";

/** Site MkDocs đã build (thư mục `*-mkdocs`) trong iframe; trả token đăng nhập cho nút nghe TTS qua postMessage. */
export default function SiteView(props: { path: string }) {
  const [url, setUrl] = createSignal("");
  const [err, setErr] = createSignal("");
  // lấp đầy khung trình duyệt (không dùng Fullscreen API), giống Office/PDF
  const [wide, setWide] = createSignal(false);
  onEsc((e) => wide() && !inField(e) && (setWide(false), true));
  let fr: HTMLIFrameElement | undefined;
  const onMsg = (e: MessageEvent) => {
    if (!fr || e.source !== fr.contentWindow || e.data?.nk !== "tok?") return;
    fr.contentWindow?.postMessage({ nk: "tok", token: token(), rate: ui().ttsRate }, new URL(url(), location.href).origin);
  };
  window.addEventListener("message", onMsg);
  onCleanup(() => window.removeEventListener("message", onMsg));
  onMount(async () => {
    try {
      setUrl(await api.mkdocsOpen(props.path));
    } catch (e: any) {
      setErr(String(e?.message ?? e));
    }
  });
  return (
    <div class="site-wrap" classList={{ "vw-wide": wide() }}>
      <Show when={err()}><p class="err">{err()}</p></Show>
      <button class="fs-btn" onClick={() => setWide((w) => !w)} title={wide() ? t("vw.fsExit") : t("vw.fsEnter")}>
        <Icon name={wide() ? "compress" : "expand"} size={17} />
      </button>
      <Show when={url()}><iframe ref={fr} class="site-frame" src={url()} /></Show>
    </div>
  );
}
