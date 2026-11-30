import { For, Show, createResource, createSignal, onMount } from "solid-js";
import { SECRET_ROOT, api, isSecret, type OnConflict, type TrashItem } from "./api";
import { fmtSize } from "./format";
import { fmtDateTime, fmtNum, t } from "./i18n";
import { Icon, ext, kindOf } from "./icons";

/** Lấy phần `{"error": "..."}` từ lỗi `req` cho dễ đọc. */
export function errText(e: unknown): string {
  const m = String((e as Error)?.message ?? e);
  const j = m.match(/\{.*\}/);
  try {
    return j ? JSON.parse(j[0]).error : m;
  } catch {
    return m;
  }
}

export const joinPath = (dir: string, name: string) => (dir ? `${dir}/${name}` : name);
const baseName = (p: string) => p.split("/").pop() ?? p;
/** Đường dẫn để hiện (bỏ tiền tố nội bộ của khu Bí mật). */
const shown = (p: string) => (isSecret(p) ? p.slice(SECRET_ROOT.length + 1) : p);

function badName(n: string): string {
  if (!n) return t("f.badEmpty");
  if (n.includes("/") || n.includes("\\")) return t("f.badSlash");
  if (n === "." || n === "..") return t("f.badDot");
  if (n.startsWith(".")) return t("f.badHidden");
  return "";
}

function Head(props: { title: string; onClose: () => void }) {
  return (
    <div class="modal-head">
      <h3>{props.title}</h3>
      <button type="button" class="icon-btn" onClick={props.onClose}><Icon name="close" /></button>
    </div>
  );
}

/** Hỏi 1 cái tên: thư mục mới, đổi tên. */
export function NameDialog(props: {
  title: string;
  label: string;
  initial?: string;
  ok: string;
  onSubmit: (name: string) => Promise<void>;
  onClose: () => void;
}) {
  const [name, setName] = createSignal(props.initial ?? "");
  const [err, setErr] = createSignal("");
  const [busy, setBusy] = createSignal(false);
  let input!: HTMLInputElement;
  onMount(() => {
    input.focus();
    // Đổi tên: chọn phần tên, chừa đuôi file.
    const dot = (props.initial ?? "").lastIndexOf(".");
    input.setSelectionRange(0, dot > 0 ? dot : input.value.length);
  });
  return (
    <div class="modal-bg" onClick={() => !busy() && props.onClose()}>
      <form
        class="modal glass form"
        onClick={(e) => e.stopPropagation()}
        onSubmit={async (e) => {
          e.preventDefault();
          const n = name().trim();
          const bad = badName(n);
          if (bad) return setErr(bad);
          setBusy(true);
          try {
            await props.onSubmit(n);
          } catch (e) {
            setErr(errText(e));
          } finally {
            setBusy(false);
          }
        }}
      >
        <Head title={props.title} onClose={props.onClose} />
        <label>{props.label}</label>
        <input ref={input} value={name()} onInput={(e) => { setName(e.currentTarget.value); setErr(""); }} autocomplete="off" spellcheck={false} />
        <Show when={err()}><p class="err">{err()}</p></Show>
        <button type="submit" class="btn primary block" disabled={busy() || name().trim() === (props.initial ?? "")}>
          {busy() ? t("f.saving") : props.ok}
        </button>
      </form>
    </div>
  );
}

/** Đích đã có: chọn 1 cách xử lý file trùng cho cả lượt chuyển/chép. */
export function ConflictDialog(props: { name: string; onPick: (p: OnConflict | null) => void }) {
  return (
    <div class="modal-bg" onClick={() => props.onPick(null)}>
      <div class="modal glass form" onClick={(e) => e.stopPropagation()}>
        <Head title={t("f.conflictTitle")} onClose={() => props.onPick(null)} />
        <p>{t("f.conflictMsg", { name: props.name })}</p>
        <button class="btn primary block" onClick={() => props.onPick("keep_both")}>{t("f.conflictKeepBoth")}</button>
        <button class="btn block" onClick={() => props.onPick("overwrite")}>{t("f.conflictOverwrite")}</button>
        <button class="btn ghost block" onClick={() => props.onPick("skip")}>{t("f.conflictSkip")}</button>
      </div>
    </div>
  );
}

/** Click file chưa có trình xem: báo rõ thay vì tự tải, cho bấm tải xuống. */
export function NoPreviewDialog(props: { name: string; size?: number; onDownload: () => void; onClose: () => void }) {
  const k = () => kindOf(props.name, false);
  return (
    <div class="modal-bg" onClick={props.onClose}>
      <div class="modal glass form no-prev" onClick={(e) => e.stopPropagation()}>
        <Head title={t("f.noPreview")} onClose={props.onClose} />
        <div class="no-prev-file">
          <span class="fi" style={{ color: k().color }}><Icon name={k().icon} size={22} /></span>
          <div>
            <b title={props.name}>{props.name}</b>
            <span class="muted sm">{[ext(props.name), props.size !== undefined ? fmtSize(props.size) : ""].filter(Boolean).join(" · ")}</span>
          </div>
        </div>
        <p class="muted sm">{t("f.noPreviewMsg")}</p>
        <div class="no-prev-act">
          <button class="btn ghost" onClick={props.onClose}>{t("c.close")}</button>
          <button class="btn primary" onClick={() => { props.onDownload(); props.onClose(); }}><Icon name="download" /> {t("f.download")}</button>
        </div>
      </div>
    </div>
  );
}

/** Chọn thư mục đích: duyệt cây từng cấp, không cho chọn chính mục đang chuyển. */
export function MoveDialog(props: {
  paths: string[];
  start: string;
  copy?: boolean;
  /** chỉ chọn 1 thư mục (không chuyển/chép): tiêu đề + nhãn nút riêng, không vào Bí mật */
  pick?: { title: string; label: string };
  onSubmit: (dest: string) => Promise<void>;
  onClose: () => void;
}) {
  const [cur, setCur] = createSignal(props.start);
  const [err, setErr] = createSignal("");
  const [busy, setBusy] = createSignal(false);
  const [dirs] = createResource(cur, async (p) => {
    try {
      const r = await api.files(p, { sort: "name", desc: false, offset: 0, limit: 1000 });
      setErr("");
      return r.entries.filter((e) => e.is_dir);
    } catch (e) {
      setErr(isSecret(p) ? t("f.secretLocked") : errText(e));
      return [];
    }
  });
  const blocked = (p: string) => props.paths.some((m) => p === m || p.startsWith(m + "/"));
  const sameDir = () => !props.copy && props.paths.length > 0 && props.paths.every((m) => m.split("/").slice(0, -1).join("/") === cur());
  const root = () => (isSecret(cur()) ? SECRET_ROOT : "");
  /** Chuyển từ file thường vào Bí mật: bản gốc bị xoá hẳn. */
  const intoSecret = () => isSecret(cur()) && !isSecret(props.paths[0] ?? "");
  const crumbs = () => cur().split("/").filter(Boolean).filter((c) => c !== SECRET_ROOT);
  const title = () => props.pick?.title ?? (props.paths.length === 1 ? t(props.copy ? "f.copyOne" : "f.moveOne", { name: baseName(props.paths[0]) }) : t(props.copy ? "f.copyMany" : "f.moveMany", { n: props.paths.length }));
  return (
    <div class="modal-bg" onClick={() => !busy() && props.onClose()}>
      <div class="modal glass form" onClick={(e) => e.stopPropagation()}>
        <Head title={title()} onClose={props.onClose} />
        <Show when={!props.pick}>
        <div class="seg pick-root">
          <button classList={{ on: !root() }} onClick={() => setCur("")}><Icon name="home" size={15} /> {t("f.allFiles")}</button>
          <button classList={{ on: !!root() }} onClick={() => setCur(SECRET_ROOT)}><Icon name="lock" size={15} /> {t("f.secret")}</button>
        </div>
        </Show>
        <nav class="crumbs pick-crumbs">
          <button class="crumb" onClick={() => setCur(root())}><Icon name={root() ? "lock" : "home"} size={16} /></button>
          <For each={crumbs()}>
            {(c, i) => (
              <>
                <Icon name="chevron" size={14} class="ic dim" />
                <button class="crumb" classList={{ cur: i() === crumbs().length - 1 }} onClick={() => setCur(joinPath(root(), crumbs().slice(0, i() + 1).join("/")))}>
                  {c}
                </button>
              </>
            )}
          </For>
        </nav>
        <div class="pick-list">
          <Show when={!dirs.loading} fallback={<p class="muted sm pad">{t("c.loading")}</p>}>
            <For each={dirs() ?? []} fallback={<p class="muted sm pad">{t("f.noSubdirs")}</p>}>
              {(d) => (
                <button class="pick-row" disabled={blocked(d.path)} onClick={() => setCur(d.path)}>
                  <Icon name="folder" /> <span class="fname">{d.name}</span> <Icon name="chevron" size={14} class="ic dim" />
                </button>
              )}
            </For>
          </Show>
        </div>
        <Show when={err()}><p class="err">{err()}</p></Show>
        <Show when={intoSecret() && !props.copy}>
          <p class="muted sm" innerHTML={t("f.intoSecret")} />
        </Show>
        <div class="pick-foot">
          <button type="button" class="btn ghost" onClick={async () => {
            const n = prompt(t("f.newFolderPrompt"))?.trim();
            if (!n) return;
            const bad = badName(n);
            if (bad) return setErr(bad);
            try {
              await api.mkdir(joinPath(cur(), n));
              setCur(joinPath(cur(), n));
            } catch (e) {
              setErr(errText(e));
            }
          }}>
            <Icon name="plus" /> {t("f.newFolder")}
          </button>
          <button class="btn primary" disabled={busy() || sameDir() || blocked(cur()) || (!!props.pick && !cur())} onClick={async () => {
            setBusy(true);
            setErr("");
            try {
              await props.onSubmit(cur());
            } catch (e) {
              setErr(errText(e));
            } finally {
              setBusy(false);
            }
          }}>
            {props.pick ? props.pick.label : busy() ? (props.copy ? t("f.copying") : t("f.moving")) : props.copy ? t("f.copyHere") : t("f.moveHere")}
          </button>
        </div>
      </div>
    </div>
  );
}

export function TrashPage(props: { onError: (m: string) => void; onChanged: () => void; secret?: boolean; view: "list" | "grid"; onView: (v: "list" | "grid") => void }) {
  const [items, { refetch }] = createResource(() => api.trash(props.secret));
  const [cfg] = createResource(() => api.config().catch(() => ({ trash_days: 30 })));
  const [busy, setBusy] = createSignal<string | null>(null);
  const total = () => (items() ?? []).reduce((a, t) => a + t.size, 0);
  const run = async (key: string, f: () => Promise<void>) => {
    setBusy(key);
    try {
      await f();
      props.onChanged();
    } catch (e) {
      props.onError(errText(e));
    } finally {
      setBusy(null);
      refetch();
    }
  };
  const purge = (it: TrashItem) => {
    if (confirm(t("trash.purgeOne", { name: baseName(it.orig_path) }))) run(it.id, () => api.purge(it.id, props.secret));
  };
  const sub = (it: TrashItem) => (<>{it.is_dir ? t("f.filesN", { n: fmtNum(it.files) }) + " · " : ""}{fmtSize(it.size)} · {fmtDateTime(it.deleted_at)}</>);
  const emptyBox = (
    <Show when={!items.loading}>
      <div class="empty"><Icon name="trash" size={48} /><p>{t("trash.empty")}</p></div>
    </Show>
  );
  return (
    <div class="trash">
      <div class="toolbar">
        <h2 class="tb-title"><Icon name={props.secret ? "lock" : "trash"} /> {props.secret ? t("trash.secretTitle") : t("trash.title")}</h2>
        <span class="muted sm hide-xs">{t("trash.auto", { days: cfg()?.trash_days ?? 30 })}</span>
        <div class="seg">
          <button classList={{ on: props.view === "list" }} title={t("f.list")} onClick={() => props.onView("list")}><Icon name="list" /></button>
          <button classList={{ on: props.view === "grid" }} title={t("f.grid")} onClick={() => props.onView("grid")}><Icon name="grid" /></button>
        </div>
        <button class="btn danger sm" style={{ "margin-left": "auto" }} disabled={!items()?.length || !!busy()} onClick={() => {
          if (confirm(t("trash.purgeAll", { n: items()!.length, size: fmtSize(total()) }))) run("all", () => api.emptyTrash(props.secret));
        }}>
          {busy() === "all" ? t("trash.cleaning") : t("trash.clean")}
        </button>
      </div>
      <Show when={props.view === "list"} fallback={
        <div class="scroll"><div class="grid">
          <For each={items() ?? []} fallback={emptyBox}>
            {(it) => (
              <div class="tile tstatic">
                <div class="tile-art"><Icon name={it.is_dir ? "folder" : "file"} size={44} /></div>
                <div class="tile-meta"><span class="fname" title={shown(it.orig_path)}>{baseName(it.orig_path)}</span></div>
                <span class="tile-sub">{sub(it)}</span>
                <div class="tile-act">
                  <button class="btn sm ghost" disabled={!!busy()} onClick={() => run(it.id, () => api.restore(it.id, props.secret))}>
                    <Icon name="back" /> <span>{t("trash.restore")}</span>
                  </button>
                  <button class="btn sm danger" disabled={!!busy()} title={t("trash.delTitle")} onClick={() => purge(it)}>
                    <Icon name="trash" />
                  </button>
                </div>
              </div>
            )}
          </For>
        </div></div>
      }>
      <div class="scroll">
        <For each={items() ?? []} fallback={emptyBox}>
          {(it) => (
            <div class="row trow">
              <span class="c-name">
                <span class="fi"><Icon name={it.is_dir ? "folder" : "file"} size={20} /></span>
                <span class="fcol">
                  <span class="fname" title={shown(it.orig_path)}>{baseName(it.orig_path)}</span>
                  <span class="fpath">
                    {shown(it.orig_path).includes("/") ? shown(it.orig_path).split("/").slice(0, -1).join("/") + " · " : ""}
                    {sub(it)}
                  </span>
                </span>
              </span>
              <span class="tact">
                <button class="btn sm ghost" disabled={!!busy()} onClick={() => run(it.id, () => api.restore(it.id, props.secret))}>
                  <Icon name="back" /> <span class="hide-xs">{t("trash.restore")}</span>
                </button>
                <button class="btn sm danger" disabled={!!busy()} title={t("trash.delTitle")} onClick={() => purge(it)}>
                  <Icon name="trash" />
                </button>
              </span>
            </div>
          )}
        </For>
      </div>
      </Show>
      <div class="foot">
        <span>{t("trash.count", { n: (items() ?? []).length })}</span>
        <span>{fmtSize(total())}</span>
      </div>
    </div>
  );
}
