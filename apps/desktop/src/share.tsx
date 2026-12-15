import { For, Show, createResource, createSignal } from "solid-js";
import { api, realServer, type LinkMeta, type ShareRow } from "./api";
import { fmtDate, t } from "./i18n";
import { errText } from "./fileops";
import { Icon } from "./icons";

const expText = (e: number | null) => (!e ? t("sh.forever") : e * 1000 < Date.now() ? t("sh.expired", { d: fmtDate(e) }) : t("sh.until", { d: fmtDate(e) }));

/** Dialog quản lý chia sẻ + link công khai cho 1 file/thư mục của mình.
 *  owner: chia sẻ lại mục người khác chia sẻ cho tôi (quyền ≤ myPerm, không có link công khai). */
export function ShareDialog(props: { path: string; owner?: string; myPerm?: string; onClose: () => void; onError: (m: string) => void }) {
  const [rows, { refetch }] = createResource(() => props.path, (p) => api.shares(p, props.owner).catch((e) => (props.onError(errText(e)), [] as ShareRow[])));
  const [user, setUser] = createSignal("");
  const [perm, setPerm] = createSignal("view");
  const [pw, setPw] = createSignal("");
  const [days, setDays] = createSignal("");
  const name = () => props.path.split("/").pop() ?? props.path;
  const run = async (f: () => Promise<unknown>) => {
    try {
      await f();
      refetch();
    } catch (e) {
      props.onError(errText(e));
    }
  };
  const userShares = () => (rows() ?? []).filter((r) => r.target);
  const links = () => (rows() ?? []).filter((r) => r.token);
  const linkUrl = (t: string) => `${realServer()}/s/${t}`;
  const copyLink = async (t: string) => {
    try {
      await navigator.clipboard?.writeText(linkUrl(t));
    } catch {
      props.onError(`Link: ${linkUrl(t)}`);
    }
  };
  return (
    <div class="modal-bg" onClick={props.onClose}>
      <div class="modal glass" onClick={(e) => e.stopPropagation()}>
        <div class="modal-head">
          <h3>{t("sh.dlgTitle", { name: name() })}</h3>
          <button class="icon-btn" onClick={props.onClose}><Icon name="close" /></button>
        </div>
        <Show when={rows.loading}><p class="muted">{t("c.loading")}</p></Show>
        <div class="sh-sec">
          <b>{t("sh.toUser")}</b>
          <div class="sh-add">
            <input value={user()} onInput={(e) => setUser(e.currentTarget.value)} placeholder={t("u.username")} />
            <select value={perm()} onChange={(e) => setPerm(e.currentTarget.value)} title={t("sh.perm")}>
              <option value="view">{t("sh.canView")}</option>
              <Show when={!props.owner || props.myPerm === "edit"}><option value="edit">{t("sh.canEdit")}</option></Show>
            </select>
            <button class="btn primary sm" onClick={() => user().trim() && run(() => api.shareWith(props.path, user().trim(), perm(), props.owner).then(() => setUser("")))}>{t("c.add")}</button>
          </div>
          <For each={userShares()} fallback={<p class="muted xs">{t("sh.noShares")}</p>}>
            {(r) => (
              <div class="sh-row">
                <Icon name="user" size={15} class="ic muted" />
                <span>{r.target}</span>
                <span class="muted xs">{r.permission === "edit" ? t("sh.canEdit") : t("sh.canView")} · {expText(r.expires_at)}{r.granted_by && !props.owner ? ` · ${t("sh.via", { name: r.granted_by })}` : ""}</span>
                <span class="grow" />
                <button class="icon-btn sm danger" title={t("sh.revoke")} onClick={() => confirm(t("sh.revokeAsk", { name: r.target ?? "" })) && run(() => api.unshare(r.id))}><Icon name="trash" size={13} /></button>
              </div>
            )}
          </For>
        </div>
        <Show when={!props.owner}>
        <div class="sh-sec">
          <b>{t("sh.pubTitle")}</b>
          <div class="sh-add">
            <input type="password" value={pw()} onInput={(e) => setPw(e.currentTarget.value)} placeholder={t("sh.pwPh")} autocomplete="new-password" />
            <select value={days()} onChange={(e) => setDays(e.currentTarget.value)} title={t("sh.expiry")}>
              <option value="">{t("sh.forever")}</option>
              <option value="1">{t("sh.d1")}</option>
              <option value="7">{t("sh.d7")}</option>
              <option value="30">{t("sh.d30")}</option>
            </select>
            <button class="btn primary sm" onClick={() => run(() => api.createLink(props.path, pw(), days() ? +days() : null))}>{t("sh.makeLink")}</button>
          </div>
          <For each={links()} fallback={<p class="muted xs">{t("sh.noLinks")}</p>}>
            {(r) => (
              <div class="sh-row">
                <Icon name="copy" size={15} class="ic muted" />
                <input class="sh-link" readonly value={linkUrl(r.token!)} onFocus={(e) => e.currentTarget.select()} title={t("sh.copyHint")} />
                <span class="muted xs">{r.has_password ? t("sh.hasPw") : t("sh.noPw")} · {expText(r.expires_at)}</span>
                <span class="grow" />
                <button class="btn ghost sm" onClick={() => copyLink(r.token!)}>{t("c.copyBtn")}</button>
                <button class="icon-btn sm danger" title={t("sh.delLink")} onClick={() => confirm(t("sh.delLinkAsk")) && run(() => api.unshare(r.id))}><Icon name="trash" size={13} /></button>
              </div>
            )}
          </For>
        </div>
        </Show>
        <p class="muted xs">{props.owner ? t("sh.reshareNote") : t("sh.note")}</p>
      </div>
    </div>
  );
}

/** Cổng link công khai: kiểm tra link, hỏi mật khẩu nếu cần; mở được thì App hiện giao diện duyệt file chỉ xem. */
export function PublicGate(props: { token: string; onOpen: (m: LinkMeta, pw: string) => void }) {
  const [pw, setPw] = createSignal("");
  const [tried, setTried] = createSignal("");
  const [gone, setGone] = createSignal("");
  // 401 = sai/thiếu mật khẩu -> hiện ô nhập; lỗi khác = link hỏng/hết hạn.
  const [meta] = createResource(
    () => ({ t: props.token, p: tried() }),
    async (v): Promise<LinkMeta | null> => {
      try {
        setGone("");
        const m = await api.linkMeta(v.t, v.p || undefined);
        if (!m.locked) props.onOpen(m, v.p);
        return m;
      } catch (e) {
        if (String((e as Error)?.message ?? e).includes("unauthorized")) return { title: "", is_dir: true, locked: true, expires_at: null };
        setGone(errText(e));
        return null;
      }
    },
  );
  return (
    <div class="auth">
      <div class="auth-card glass pub">
        <h2>{t("sh.pubH2")}</h2>
        <Show when={meta.loading}><p class="muted">{t("c.loading")}</p></Show>
        <Show when={!meta.loading && gone()}><p class="err">{gone()}</p></Show>
        <Show when={meta()?.locked}>
          <Show when={meta()!.title}><h3>{meta()!.title}</h3></Show>
          <p class="muted">{t("sh.needPw")}</p>
          <Show when={tried() && !meta.loading}><p class="err">{t("sh.badPw")}</p></Show>
          <div class="sh-add">
            <input type="password" value={pw()} onInput={(e) => setPw(e.currentTarget.value)} placeholder={t("sh.pwLinkPh")} onKeyDown={(e) => e.key === "Enter" && setTried(pw())} />
            <button class="btn primary sm" onClick={() => setTried(pw())}>{t("c.open")}</button>
          </div>
        </Show>
        <a class="link sm" href="#/">{t("login.go")}</a>
      </div>
    </div>
  );
}
