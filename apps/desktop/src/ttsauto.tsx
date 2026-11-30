import { For, Show, createResource, createSignal, onCleanup } from "solid-js";
import { api, type TtsAutoStatus, type TtsEngine } from "./api";
import { errText } from "./fileops";
import { fmtNum, t } from "./i18n";
import { Icon } from "./icons";

/** % với 1 chữ số thập phân. */
const pct = (done: number, total: number) => (total ? (Math.floor((done / total) * 1000) / 10).toFixed(1) : "0.0");
const ENGINES: TtsEngine[] = ["vieneu", "edge"];

/** Chọn engine dạng nút bật (VienEU | Edge). */
function EnginePick(props: { value: TtsEngine; disabled?: boolean; title?: string; onPick: (e: TtsEngine) => void }) {
  return (
    <div class="seg wide tts-eng" classList={{ off: props.disabled }} title={props.title}>
      <For each={ENGINES}>
        {(e) => (
          <button type="button" classList={{ on: props.value === e }} disabled={props.disabled} onClick={() => props.value !== e && props.onPick(e)}>
            {t(`tts.eng.${e}`)}
          </button>
        )}
      </For>
    </div>
  );
}

/** Cài đặt > TTS: engine mặc định + thư mục tạo sẵn mp3 cho từng đoạn của mọi file md bên trong. */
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
        <h2>{t("tts.voice")}</h2>
        <p class="muted sm">{t("tts.voiceDesc")}</p>
        <div class="tts-def">
          <span class="tts-lbl">{t("tts.defEngine")}</span>
          <EnginePick value={st()?.default_engine ?? "vieneu"} onPick={(e) => void act(() => api.setTtsEngine(e))} />
        </div>
      </section>
      <section class="set-card">
        <h2>{t("tts.title")}</h2>
        <p class="muted sm">{t("tts.desc")}</p>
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
            return !w.paused && c && c[0].startsWith(w.path + "/") ? c : null;
          };
          const full = () => w.total > 0 && w.done >= w.total && !w.scanning;
          const chip = (): [string, string] =>
            w.paused ? [t("tts.stPaused"), "warn"] : full() ? [t("tts.stDone"), "good"] : w.scanning && !w.total ? [t("tts.stScan"), "soft"] : [t("tts.stRun"), "soft"];
          return (
            <section class="set-card tts-watch" classList={{ paused: w.paused }}>
              <div class="tts-head">
                <span class="fi repo-ic"><Icon name="listen" size={20} /></span>
                <div class="tts-title">
                  <button class="link" title={w.path} onClick={() => props.onOpen(w.path)}><Icon name="folder" size={14} /> {w.path}</button>
                  <span class="muted sm">
                    {t("tts.paras", { done: fmtNum(w.done), total: fmtNum(w.total) })} · {t("f.filesN", { n: fmtNum(w.files) })}
                  </span>
                </div>
                <span class={`tag ${chip()[1]}`}>{chip()[0]}</span>
                <b class="tts-pct">{pct(w.done, w.total)}%</b>
              </div>
              <div class="tts-bar"><div style={{ width: `${pct(w.done, w.total)}%` }} /></div>
              <Show when={cur() || w.scanning || w.editing}>
                <div class="muted sm tts-meta">
                  <Show when={cur()}>
                    {(c) => <span class="tts-cur" title={c()[0]}>{t("tts.current", { file: c()[0].slice(w.path.length + 1), n: fmtNum(c()[1]) })}</span>}
                  </Show>
                  <Show when={w.scanning}><span>{t("tts.scanning", { n: fmtNum(w.scanning) })}</span></Show>
                  <Show when={w.editing}><span>{t("tts.editing", { n: fmtNum(w.editing) })}</span></Show>
                </div>
              </Show>
              <div class="tts-act">
                <span class="tts-lbl">{t("tts.engine")}</span>
                <EnginePick value={w.engine} disabled={!w.paused} title={w.paused ? undefined : t("tts.engineLocked")}
                  onPick={(e) => void act(() => api.setTtsEngine(e, w.path))} />
                <span class="grow" />
                <Show when={w.paused} fallback={
                  <button class="btn ghost sm" onClick={() => void act(() => api.ttsAutoPause(w.path, true))}>
                    <Icon name="pause" /> {t("tts.pause")}
                  </button>
                }>
                  <button class="btn primary sm" onClick={() => void act(() => api.ttsAutoPause(w.path, false))}>
                    <Icon name="play" /> {t("tts.resume")}
                  </button>
                </Show>
                <button class="btn danger sm" title={t("tts.remove")} onClick={() => {
                  if (confirm(t("tts.removeAsk", { path: w.path }))) void act(() => api.ttsAutoRemove(w.path));
                }}><Icon name="trash" /></button>
              </div>
            </section>
          );
        }}
      </For>
    </>
  );
}
