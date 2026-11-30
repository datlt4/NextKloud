import { For, Show, createResource, createSignal, onCleanup } from "solid-js";
import { api, type TtsAutoStatus } from "./api";
import { errText } from "./fileops";
import { fmtNum, t } from "./i18n";
import { Icon } from "./icons";

/** % với 1 chữ số thập phân. */
const pct = (done: number, total: number) => (total ? (Math.floor((done / total) * 1000) / 10).toFixed(1) : "0.0");

/** Tên hiển thị của engine. */
const engName = (e: string, def?: string): string =>
  e === "vieneu" ? t("tts.engineVieneu") : e === "edge" ? t("tts.engineEdge") : `${t("tts.engineAuto")} (${engName(def ?? "vieneu")})`;

/** Cài đặt > TTS tự động: thêm thư mục, nền tạo sẵn mp3 cho từng đoạn của mọi file md bên trong. */
export function TtsAutoPanel(props: { onOpen: (folder: string) => void; onError: (m: string) => void }) {
  const [st, { mutate, refetch }] = createResource(() => api.ttsAuto());
  const [path, setPath] = createSignal("");
  const timer = setInterval(() => void refetch(), 3000);
  onCleanup(() => clearInterval(timer));
  const act = async (f: () => Promise<TtsAutoStatus>) => {
    try {
      mutate(await f());
    } catch (e) {
      props.onError(errText(e));
    }
  };
  const add = async (e: Event) => {
    e.preventDefault();
    const p = path().trim().replace(/^\/+|\/+$/g, "");
    if (!p) return;
    await act(() => api.ttsAutoAdd(p));
    setPath("");
  };
  return (
    <>
      <section class="set-card">
        <h2>{t("tts.title")}</h2>
        <p class="muted sm">{t("tts.desc")}</p>
        <div class="tts-add tts-default">
          <label for="tts-def-eng">{t("tts.defaultEngine")}</label>
          <select id="tts-def-eng" value={st()?.defaultEngine ?? "vieneu"} onChange={(e) => void act(() => api.ttsAutoDefault(e.currentTarget.value))}>
            <option value="vieneu">{t("tts.engineVieneu")}</option>
            <option value="edge">{t("tts.engineEdge")}</option>
          </select>
        </div>
        <p class="muted sm">{t("tts.defaultEngineDesc")}</p>
        <form class="tts-add" onSubmit={add}>
          <input value={path()} onInput={(e) => setPath(e.currentTarget.value)} placeholder={t("tts.pathPh")} spellcheck={false} />
          <button class="btn primary" disabled={!path().trim()}><Icon name="plus" /> {t("tts.add")}</button>
        </form>
      </section>
      <For each={st()?.watches ?? []} fallback={
        <Show when={!st.loading}>
          <section class="set-card"><p class="muted sm">{t("tts.empty")}</p></section>
        </Show>
      }>
        {(w) => {
          const cur = () => {
            const c = st()?.current;
            return c && c[0].startsWith(w.path + "/") ? c : null;
          };
          return (
            <section class="set-card tts-watch">
              <div class="tts-head">
                <button class="link" onClick={() => props.onOpen(w.path)}><Icon name="folder" size={14} /> {w.path}</button>
                <span class="grow" />
                <b class="tts-pct">{pct(w.done, w.total)}%</b>
                <Show when={w.paused} fallback={
                  <button class="btn ghost sm" title={t("tts.pause")} onClick={() => void act(() => api.ttsAutoPause(w.path, true))}>
                    <Icon name="pause" /> <span class="hide-xs">{t("tts.pause")}</span>
                  </button>
                }>
                  <button class="btn primary sm" title={t("tts.resume")} onClick={() => void act(() => api.ttsAutoPause(w.path, false))}>
                    <Icon name="play" /> <span class="hide-xs">{t("tts.resume")}</span>
                  </button>
                </Show>
                <button class="btn danger sm" title={t("tts.remove")} onClick={() => {
                  if (confirm(t("tts.removeAsk", { path: w.path }))) void act(() => api.ttsAutoRemove(w.path));
                }}><Icon name="trash" /></button>
              </div>
              <div class="tts-bar"><div style={{ width: `${pct(w.done, w.total)}%` }} /></div>
              <div class="muted sm tts-meta">
                <span>{t("tts.paras", { done: fmtNum(w.done), total: fmtNum(w.total) })}</span>
                <Show when={w.paused}><span>{t("tts.pausedTag")}</span></Show>
                <Show when={w.paused} fallback={<span>{engName(w.engine, st()?.defaultEngine)}</span>}>
                  <select value={w.engine} title={t("tts.engine")} onChange={(e) => void act(() => api.ttsAutoEngine(w.path, e.currentTarget.value))}>
                    <option value="auto">{t("tts.engineAuto")}</option>
                    <option value="vieneu">{t("tts.engineVieneu")}</option>
                    <option value="edge">{t("tts.engineEdge")}</option>
                  </select>
                </Show>
              </div>
              <div class="muted sm tts-meta">
                <span>{t("f.filesN", { n: fmtNum(w.files) })}</span>
                <Show when={w.scanning}><span>{t("tts.scanning", { n: fmtNum(w.scanning) })}</span></Show>
                <Show when={w.editing}><span>{t("tts.editing", { n: fmtNum(w.editing) })}</span></Show>
              </div>
              <Show when={cur()}>
                {(c) => <div class="muted sm tts-cur" title={c()[0]}>{t("tts.current", { file: c()[0].slice(w.path.length + 1), n: fmtNum(c()[1]) })}</div>}
              </Show>
            </section>
          );
        }}
      </For>
    </>
  );
}
