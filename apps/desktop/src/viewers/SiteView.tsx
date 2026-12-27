import { Show, createSignal, onCleanup, onMount } from "solid-js";
import { api, token } from "../api";

/** Site MkDocs đã build (thư mục `*-mkdocs`) trong iframe; trả token đăng nhập cho nút nghe TTS qua postMessage. */
export default function SiteView(props: { path: string }) {
  const [url, setUrl] = createSignal("");
  const [err, setErr] = createSignal("");
  let fr: HTMLIFrameElement | undefined;
  const onMsg = (e: MessageEvent) => {
    if (!fr || e.source !== fr.contentWindow || e.data?.nk !== "tok?") return;
    fr.contentWindow?.postMessage({ nk: "tok", token: token() }, new URL(url(), location.href).origin);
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
    <div class="site-wrap">
      <Show when={err()}><p class="err">{err()}</p></Show>
      <Show when={url()}><iframe ref={fr} class="site-frame" src={url()} /></Show>
    </div>
  );
}
