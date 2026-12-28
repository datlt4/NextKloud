// Nhỏ gọn: client cho backend /api + TTS service. Không dep ngoài solid.
import { t } from "./i18n";
/** Chạy trong app Tauri (desktop/mobile) thay vì trình duyệt web. */
export function isTauri(): boolean {
  return typeof window !== "undefined" && !!(window as any).__TAURI_INTERNALS__;
}

/** App Tauri trên điện thoại (Android/iOS): không có đồng bộ thư mục. */
export function isMobileApp(): boolean {
  return isTauri() && /Android|iPhone|iPad|iPod/.test(navigator.userAgent);
}

export function isSelfHostedWeb(): boolean {
  // Web serve từ chính backend -> cùng origin, khỏi nhập tay.
  // App Tauri (kể cả URL tauri.localhost bắt đầu bằng http) luôn cần nhập server tay.
  return window.location.protocol.startsWith("http") && !isTauri();
}

/** Địa chỉ server người dùng nhập (hiện trên ô Server, dùng trong link chia sẻ). */
export function realServer(): string {
  // Web serve từ chính backend -> cùng origin, khỏi nhập tay (bỏ qua giá trị cũ).
  if (isSelfHostedWeb()) return window.location.origin;
  const saved = localStorage.getItem("nk-server");
  if (saved) return saved.replace(/\/+$/, "");
  return "http://mini:8011";
}

// Trang tauri:// trên iOS bị WebKit chặn server http thường (mixed content): đi qua proxy 127.0.0.1
// trong app (src-tauri/src/proxy.rs). Android (http://tauri.localhost) và web gọi thẳng.
const isIos = isTauri() && /iPhone|iPad|iPod/.test(navigator.userAgent);
let proxyBase = "";
/** Header cố định (mỗi dòng "Tên: giá trị", vd token Pangolin) gắn vào mọi request của app; web không dùng. */
export const proxyHeaders = () => (isTauri() ? (localStorage.getItem("nk-headers") ?? "").trim() : "");
/** Có header hoặc đã đăng nhập PIN Pangolin: mọi request đi qua proxy cục bộ để được gắn header/cookie. */
const proxyOn = () => isTauri() && (!!proxyHeaders() || !!localStorage.getItem("nk-pin"));

/** Địa chỉ dùng để gọi mạng: proxy cục bộ nếu cần, không thì chính server. */
export function serverOrigin(): string {
  const s = realServer();
  return proxyBase && (s.startsWith("http://") || proxyOn()) ? proxyBase : s;
}

/** Gọi trước khi render và mỗi lần đổi server; true nếu địa chỉ gọi mạng đã đổi (proxy mới). */
export async function syncServerProxy(): Promise<boolean> {
  const hdrs = proxyHeaders();
  const old = proxyBase;
  if (!isIos && !proxyOn()) {
    proxyBase = "";
    return !!old;
  }
  const s = realServer();
  if (s.startsWith("http://") || proxyOn()) {
    const { invoke } = await import("@tauri-apps/api/core");
    proxyBase = await invoke<string>("set_server", { url: s, headers: hdrs });
  } else proxyBase = "";
  return proxyBase !== old;
}

// iOS thu hồi socket của app bị treo: proxy có thể đổi cổng khi app quay lại.
if (isTauri()) {
  document.addEventListener("visibilitychange", async () => {
    if (!document.hidden && proxyBase && (await syncServerProxy().catch(() => false))) location.reload();
  });
}

export interface Entry {
  path: string;
  name: string;
  is_dir: boolean;
  size: number;
  modified: number;
  /** Tìm theo nội dung: đoạn chữ quanh chỗ khớp. */
  snippet?: string;
}

export interface Page {
  entries: Entry[];
  dirs: number;
  files: number;
  bytes: number;
}

export interface ListOpts {
  sort: "name" | "size" | "modified";
  desc: boolean;
  offset: number;
  limit: number;
}

/** Đích đã có: file trùng thì ghi đè / bỏ qua / giữ cả hai. */
export type OnConflict = "overwrite" | "skip" | "keep_both";
export interface XferOpts {
  /** hỏi cách xử lý khi đích đã có; null = huỷ */
  ask?: (name: string) => Promise<OnConflict | null>;
  progress?: (done: number, total: number) => void;
}

export interface TrashItem {
  id: string;
  orig_path: string;
  is_dir: boolean;
  size: number;
  files: number;
  deleted_at: number;
}

export interface GitRepo {
  id: string;
  url: string;
  branch: string;
  folder: string;
  ssh_pub: string | null;
  interval_h: number;
  state: "pending" | "idle" | "syncing" | "error";
  last_sync: number | null;
  last_commit: string | null;
  last_error: string | null;
  files: number;
  created_at: number;
}

export interface KLabel {
  title: string;
  color: string;
}
export interface KBoard {
  id: string;
  title: string;
  labels: KLabel[];
  archived: boolean;
  position: number;
  created_at: number;
}
export interface KColumn {
  id: string;
  title: string;
  position: number;
  is_done: boolean;
  is_cancel: boolean;
  total: number;
}
export interface KCard {
  id: string;
  column_id: string;
  parent_id: string | null;
  title: string;
  description: string;
  position: number;
  labels: string[];
  color: string | null;
  due_at: number | null;
  done_at: number | null;
  created_at: number;
  updated_at: number;
  attachments: string[];
  parent_title: string | null;
  parent_cancelled: boolean | null;
  sub_total: number;
  sub_done: number;
}
export type KCardPatch = Partial<Pick<KCard, "title" | "description" | "column_id" | "position" | "labels" | "color" | "due_at" | "parent_id" | "attachments">> & { archived?: boolean };
export interface DeckPreview {
  id: number;
  title: string;
  archived: boolean;
  imported: boolean;
  stacks: { id: number; title: string; count: number; merge_into: string | null; is_done: boolean }[];
  cards: { id: number; title: string; stack_id: number; big: boolean; done: boolean; parent: number | null }[];
}
export type TaskView = "overdue" | "today" | "week" | "all" | "done";
export interface TaskItem {
  id: string;
  board_id: string;
  board_title: string;
  column_id: string;
  column_title: string;
  parent_id: string | null;
  title: string;
  due_at: number | null;
  done_at: number | null;
  labels: string[];
}
export interface Habit {
  id: string;
  title: string;
  schedule: string;
  archived: boolean;
  created_at: number;
  streak: number;
  total: number;
  done_today: boolean;
  days: string[];
}
export interface LinkMeta {
  title: string;
  is_dir: boolean;
  locked: boolean;
  expires_at: number | null;
}
export interface ShareRow {
  id: string;
  path: string;
  is_dir: boolean;
  target: string | null;
  /** người nhận đã chia sẻ lại (null = chủ file tạo) */
  granted_by: string | null;
  token: string | null;
  has_password: boolean;
  permission: string;
  expires_at: number | null;
  created_at: number;
}
export interface SharedItem {
  id: string;
  owner_id: string;
  owner_name: string;
  path: string;
  is_dir: boolean;
  permission: string;
  expires_at: number | null;
  /** người chia sẻ lại cho tôi (null = chủ file) */
  via: string | null;
}
export interface Backlink {
  path: string;
  name: string;
  snippet: string;
}
export interface VaultOutline {
  root: string;
  files: { path: string; headings: [number, string][] }[];
  assets?: string[];
}
export type NoteState = "todo" | "doing" | "done";
export interface Annotation {
  id: string;
  path: string;
  kind: "bookmark" | "note";
  anchor: string;
  quote: string;
  body: string;
  state: NoteState;
  created_at: number;
  updated_at: number;
}

export interface UserRow {
  id: string;
  username: string;
  display_name: string | null;
  avatar_v: number;
  must_reset: boolean;
  is_admin: boolean;
  quota_limit: number;
  quota_used: number;
}

export interface Me {
  id: string;
  username: string;
  display_name: string | null;
  avatar_v: number;
  is_admin: boolean;
  quota_limit: number;
  quota_used: number;
}

const encPath = (p: string) => p.split("/").map(encodeURIComponent).join("/");

/** Gốc Secret Vault trong app: "\u0000s/<path>" (NUL không có trong tên file thật) -> gọi /api/secret/*. */
export const SECRET_ROOT = "\u0000s";
export const isSecret = (p: string) => p === SECRET_ROOT || p.startsWith(SECRET_ROOT + "/");
const sRel = (p: string) => (p === SECRET_ROOT ? "" : p.slice(SECRET_ROOT.length + 1));
const sAbs = (p: string) => (p ? `${SECRET_ROOT}/${p}` : SECRET_ROOT);
/** Token mở khoá vault: sessionStorage -> đóng tab là khoá. */
export const vaultToken = () => sessionStorage.getItem("nk-vault");
export const setVaultToken = (t: string | null) => (t ? sessionStorage.setItem("nk-vault", t) : sessionStorage.removeItem("nk-vault"));
/** Lần cuối gọi API vault (để đếm ngược tự khoá). */
export let vaultSeen = 0;
const fileUrl = (path: string) => (isSecret(path) ? `/api/secret/files/${encPath(sRel(path))}` : `/api/files/${encPath(path)}`);
// Đang xem file người khác chia sẻ (ViewerOverlay trong "Được chia sẻ"): đọc file kèm ?owner=
let viewOwner: string | null = null;
export const setViewOwner = (o: string | null) => (viewOwner = o);
/** Nút tải lại: thêm tham số đổi mỗi lần để ảnh/file đang xem không lấy từ cache. */
let bust = "";
export const bustCache = () => (bust = `&r=${Date.now()}`);
// Tab "Được chia sẻ" dùng chung trình duyệt file: path là đường dẫn tuyệt đối của chủ, owner suy từ gốc share chứa path.
let sharedItems: SharedItem[] | null = null;
export const setSharedMode = (l: SharedItem[] | null) => (sharedItems = l);
export const sharedRootOf = (path: string) =>
  sharedItems
    ?.filter((i) => path === i.path || path.startsWith(i.path + "/"))
    .sort((a, b) => b.path.length - a.path.length)[0];
const ownerFor = (path: string, explicit?: string) => (isSecret(path) ? undefined : explicit ?? sharedRootOf(path)?.owner_id ?? viewOwner ?? undefined);
const ownQ = (path: string, sep: "?" | "&") => {
  const o = ownerFor(path);
  return o ? `${sep}owner=${encodeURIComponent(o)}` : "";
};
// Đang xem link công khai (#/s/<token>): các hàm đọc file đi qua /api/s/:token/*, path tương đối so với gốc link.
let pub: { token: string; pw: string } | null = null;
export const setPubLink = (l: { token: string; pw: string } | null) => (pub = l);
export const inPubLink = () => !!pub;
const pubUrl = (what: string, q: Record<string, string> = {}) => {
  const u = new URLSearchParams({ ...q, ...(pub!.pw ? { pw: pub!.pw } : {}) });
  return `/api/s/${pub!.token}/${what}?${u}`;
};
const pubFile = (path: string) => `/api/s/${pub!.token}/file/${encPath(path)}${pub!.pw ? `?pw=${encodeURIComponent(pub!.pw)}` : ""}`;
const vtQ = (path: string) => (isSecret(path) ? `&vt=${encodeURIComponent(vaultToken() ?? "")}` : "");
const noSecret = (path: string, what: string) => {
  if (isSecret(path)) throw new Error(`${what} không dùng được với file Bí mật`);
};

export function token(): string | null {
  return localStorage.getItem("nk-token");
}

const JSON_H = { "Content-Type": "application/json" };

/** raw: nội dung file người dùng (có thể là text/html hợp lệ) -> không coi HTML là lỗi proxy. */
async function req(path: string, init?: RequestInit, raw = false) {
  const tok = token();
  const sec = path.startsWith("/api/secret");
  const vt = sec ? vaultToken() : null;
  const r = await fetch(serverOrigin() + path, {
    ...init,
    headers: { ...(init?.headers || {}), ...(tok ? { Authorization: `Bearer ${tok}` } : {}), ...(vt ? { "X-Vault-Token": vt } : {}) },
  });
  if (r.status === 401) {
    // sai mat khau link cong khai (/api/s/*) khong phai token login het han -> giu nguyen
    if (!path.startsWith("/api/s/")) {
      localStorage.removeItem("nk-token");
      ttsPref = null;
    }
    throw new Error("unauthorized");
  }
  if (sec) {
    if (r.status === 403 && (await r.clone().text()).includes("vault locked")) {
      setVaultToken(null);
      window.dispatchEvent(new Event("nk-vault-locked"));
      throw new Error("Khu Bí mật đã khoá");
    }
    if (vt) vaultSeen = Date.now();
  }
  if (!r.ok) throw new Error(`${r.status} ${await r.text()}`);
  // Server trả HTML thay vì JSON (sai địa chỉ server, proxy chặn...): báo rõ thay vì "Unexpected token '<'".
  const ct = r.headers.get("content-type") ?? "";
  if (!raw && ct.includes("text/html") && (path.startsWith("/api/") || path.startsWith("/s/"))) {
    throw new Error(t("c.badJson"));
  }
  return r;
}

export const api = {
  async login(username: string, password: string) {
    const r = await fetch(serverOrigin() + "/api/auth/login", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ username, password }),
    });
    if (!r.ok) throw new Error(`HTTP ${r.status}`);
    return r.json() as Promise<{ token: string; must_reset: boolean; is_admin: boolean }>;
  },
  async changePassword(old_: string, next: string) {
    const t = token();
    const r = await fetch(serverOrigin() + "/api/auth/password", {
      method: "POST",
      headers: { "Content-Type": "application/json", ...(t ? { Authorization: `Bearer ${t}` } : {}) },
      body: JSON.stringify({ old: old_, new: next }),
    });
    if (r.status === 401) throw new Error("Mật khẩu hiện tại không đúng");
    if (r.status === 400) throw new Error("Mật khẩu mới phải có ít nhất 8 ký tự");
    if (!r.ok) throw new Error(`Đổi mật khẩu thất bại (${r.status})`);
  },
  /** 1 trang của thư mục (server phân trang, thư mục luôn trước). owner: duyệt vùng được chia sẻ. */
  async files(prefix: string, o: ListOpts, owner?: string) {
    if (pub) return (await req(pubUrl("list", { prefix, sort: o.sort, desc: String(o.desc), offset: String(o.offset), limit: String(o.limit) }))).json() as Promise<Page>;
    if (sharedItems && !prefix) {
      // gốc "Được chia sẻ": danh sách các mục được chia sẻ cho tôi
      const items = sharedItems;
      const es: Entry[] = items.map((i) => ({ path: i.path, name: i.path.split("/").pop() ?? i.path, is_dir: i.is_dir, size: 0, modified: 0 }));
      es.sort((a, b) => (o.sort === "name" ? a.name.localeCompare(b.name) * (o.desc ? -1 : 1) : 0));
      const dirs = es.filter((e) => e.is_dir).length;
      return { entries: es.slice(o.offset, o.offset + o.limit), dirs, files: es.length - dirs, bytes: 0 } as Page;
    }
    const sec = isSecret(prefix);
    const q = new URLSearchParams({ prefix: sec ? sRel(prefix) : prefix, sort: o.sort, desc: String(o.desc), offset: String(o.offset), limit: String(o.limit) });
    owner = ownerFor(prefix, owner);
    if (owner) q.set("owner", owner);
    const r = (await (await req(`${sec ? "/api/secret/list" : "/api/files"}?${q}`)).json()) as Page;
    if (sec) r.entries.forEach((e) => (e.path = sAbs(e.path)));
    return r;
  },
  /** Tìm theo nội dung file .md/.txt. */
  async searchContent(q: string): Promise<Entry[]> {
    const r = await req(`/api/search/content?q=${encodeURIComponent(q)}&limit=200`);
    const hits = (await r.json()) as { path: string; name: string; size: number; modified: number; snippet: string }[];
    return hits.map((h) => ({ ...h, is_dir: false }));
  },
  /** Tìm theo tên trên toàn bộ file. */
  /** near: đường dẫn file đang xem; nếu thuộc vùng chia sẻ thì tìm trong vùng của chủ. */
  async search(q: string, near?: string) {
    if (pub) return (await req(pubUrl("search", { q }))).json() as Promise<Entry[]>;
    const r = await req(`/api/search?q=${encodeURIComponent(q)}&limit=300${ownQ(near ?? "", "&")}`);
    return r.json() as Promise<Entry[]>;
  },
  // --- admin ---
  async users() {
    return (await req("/api/users")).json() as Promise<UserRow[]>;
  },
  async createUser(b: { username: string; password: string; quota_limit: number; is_admin: boolean }) {
    const r = await req("/api/users", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(b) });
    return r.json() as Promise<UserRow>;
  },
  async setQuota(id: string, quota_limit: number) {
    const r = await req(`/api/users/${id}/quota`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ quota_limit }),
    });
    return r.json() as Promise<UserRow>;
  },
  async resetPassword(id: string, password: string) {
    await req(`/api/users/${id}/password`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ password }),
    });
  },
  async deleteUser(id: string) {
    await req(`/api/users/${id}`, { method: "DELETE" });
  },
  async adminStats() {
    return (await req("/api/admin/stats")).json() as Promise<{
      version: string;
      storage: string;
      users: number;
      files: number;
      dirs: number;
      bytes: number;
    }>;
  },
  async adminReindex(id: string) {
    return (await req(`/api/admin/reindex/${id}`, { method: "POST" })).json() as Promise<{ files: number; bytes: number }>;
  },
  // --- hồ sơ ---
  async updateMe(display_name: string) {
    const r = await req("/api/me", {
      method: "PATCH",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ display_name }),
    });
    return r.json() as Promise<Me>;
  },
  async putAvatar(img: Blob) {
    return (await req("/api/me/avatar", { method: "PUT", body: img })).json() as Promise<Me>;
  },
  async deleteAvatar() {
    return (await req("/api/me/avatar", { method: "DELETE" })).json() as Promise<Me>;
  },
  async avatarBlob(id: string, v: number) {
    return (await req(`/api/users/${id}/avatar?v=${v}`)).blob();
  },
  /** Vé 1 phút để mở SSE (không để JWT đăng nhập trong URL). */
  async eventsTicket() {
    return ((await (await req("/api/events/ticket", { method: "POST" })).json()) as { ticket: string }).ticket;
  },
  async me() {
    const r = await req("/api/me");
    return r.json() as Promise<Me>;
  },
  /** Xoá = chuyển vào thùng rác. owner: xoá trong vùng được chia sẻ (cần quyền sửa). */
  async remove(path: string, owner?: string) {
    owner = ownerFor(path, owner);
    const u = fileUrl(path) + (owner ? `?owner=${encodeURIComponent(owner)}` : "");
    const t = (await req(u, { method: "DELETE" })).json() as Promise<TrashItem>;
    return isSecret(path) ? t.then((x) => ({ ...x, orig_path: sAbs(x.orig_path) })) : t;
  },
  async mkdir(path: string, owner?: string) {
    const sec = isSecret(path);
    owner = ownerFor(path, owner);
    await req(sec ? "/api/secret/mkdir" : "/api/mkdir", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ path: sec ? sRel(path) : path, ...(owner ? { owner } : {}) }) });
  },
  /** Ghi đè / tạo file text (dùng khi editor drawio/excalidraw lưu). */
  async saveText(path: string, text: string) {
    await this.upload(path, new Blob([text], { type: "text/plain;charset=utf-8" }));
  },
  /** URL stream trực tiếp (kèm ?t= cho <video>/<audio>/<img> không gửi được Bearer). */
  streamUrl(path: string, owner?: string) {
    if (pub) return serverOrigin() + pubFile(path);
    const t = token();
    return `${serverOrigin()}${fileUrl(path)}?t=${encodeURIComponent(t ?? "")}${bust}${vtQ(path)}${owner ? `&owner=${encodeURIComponent(owner)}` : ownQ(path, "&")}`;
  },
  /** owner: thumbnail file người khác chia sẻ (mặc định theo file đang xem trong ViewerOverlay). */
  thumbUrl(path: string, s = 256, owner?: string) {
    if (pub) return serverOrigin() + pubUrl("thumb", { path, s: String(s) });
    const t = token();
    const base = isSecret(path) ? `/api/secret/thumb/${encPath(sRel(path))}` : `/api/thumb/${encPath(path)}`;
    return `${serverOrigin()}${base}?s=${s}&t=${encodeURIComponent(t ?? "")}${bust}${vtQ(path)}${owner ? `&owner=${encodeURIComponent(owner)}` : ownQ(path, "&")}`;
  },
  async officeConfig(path: string) {
    if (pub) {
      const r = await req(`/api/s/${pub.token}/office/config`, { method: "POST", headers: JSON_H, body: JSON.stringify({ path, pw: pub.pw }) });
      return r.json() as Promise<{ config: any; token: string }>;
    }
    const sec = isSecret(path); // file bí mật: chỉ xem
    const ow = ownerFor(path);
    const owner = ow ? { owner: ow } : {}; // file được chia sẻ: server quyết xem/sửa theo quyền
    const r = await req(sec ? "/api/secret/office/config" : "/api/office/config", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ path: sec ? sRel(path) : path, ...owner }) });
    return r.json() as Promise<{ config: any; token: string }>;
  },
  async zipList(path: string, limit = 20000) {
    noSecret(path, "Xem file zip");
    const r = await req(`/api/zip/list?path=${encodeURIComponent(path)}&limit=${limit}`);
    return r.json() as Promise<{ entries: { name: string; size: number; is_dir: boolean }[]; total: number; truncated: boolean }>;
  },
  zipFileUrl(path: string, entry: string) {
    const t = token();
    return `${serverOrigin()}/api/zip/file?path=${encodeURIComponent(path)}&entry=${encodeURIComponent(entry)}&t=${encodeURIComponent(t ?? "")}`;
  },
  /** Đổi tên hoặc di chuyển (file/thư mục). owner: di chuyển trong vùng được chia sẻ. */
  async move(from: string, to: string, owner?: string, o?: XferOpts) {
    return this.xfer(from, to, false, owner, o);
  },
  async copy(from: string, to: string, owner?: string, o?: XferOpts) {
    return this.xfer(from, to, true, owner, o);
  },
  /** Chuyển/sao chép; qua lại giữa file thường và Bí mật thì server mã hoá/giải mã. */
  async xfer(from: string, to: string, keep: boolean, owner?: string, o?: XferOpts) {
    const [a, b] = [isSecret(from), isSecret(to)];
    owner = ownerFor(from, owner);
    const url = a && b ? (keep ? "/api/secret/copy" : "/api/secret/move") : !a && !b ? (keep ? "/api/copy" : "/api/move") : a ? "/api/secret/export" : "/api/secret/import";
    const body = { from: a ? sRel(from) : from, to: b ? sRel(to) : to, keep, ...(owner && !a && !b ? { owner } : {}) };
    const send = (on_conflict?: OnConflict) =>
      req(url, { method: "POST", headers: JSON_H, body: JSON.stringify(on_conflict ? { ...body, on_conflict } : body) });
    let r: Response;
    try {
      r = await send();
    } catch (e) {
      // đích đã có: hỏi cách gộp rồi gửi lại
      if (!o?.ask || !String((e as Error)?.message).includes('"code":"exists"')) throw e;
      const pol = await o.ask(to.split("/").pop() ?? to);
      if (!pol) return { files: 0 };
      r = await send(pol);
    }
    const j = (await r.json()) as { files?: number; job?: string };
    return j.job ? this.waitJob(j.job, o?.progress) : { files: j.files ?? 0 };
  },
  /** Chuyển thư mục markdown thành site MkDocs cạnh nó; trả đường dẫn đích sau khi build xong. */
  async mkdocsBuild(path: string, progress?: (done: number, total: number) => void) {
    const owner = ownerFor(path);
    const r = await req("/api/mkdocs/build", { method: "POST", headers: JSON_H, body: JSON.stringify({ path, ...(owner ? { owner } : {}) }) });
    const j = (await r.json()) as { job: string; dest: string };
    await this.waitJob(j.job, progress);
    return j.dest;
  },
  /** URL (đã kèm token) của site MkDocs để nhúng iframe. */
  async mkdocsOpen(path: string) {
    const owner = ownerFor(path);
    const r = await req("/api/mkdocs/open", { method: "POST", headers: JSON_H, body: JSON.stringify({ path, ...(owner ? { owner } : {}) }) });
    return serverOrigin() + ((await r.json()) as { url: string }).url;
  },
  /** Chờ job chạy nền (chuyển/chép thư mục lớn) xong, báo tiến độ. */
  async waitJob(id: string, progress?: (done: number, total: number) => void) {
    for (;;) {
      await new Promise((ok) => setTimeout(ok, 1000));
      const s = (await (await req(`/api/jobs/${id}`)).json()) as { state: "running" | "done" | "error"; done: number; total: number; files?: number; error?: string };
      progress?.(s.done, s.total);
      if (s.state === "done") return { files: s.files ?? 0 };
      if (s.state === "error") throw new Error(s.error ?? "error");
    }
  },
  // --- bookmark + ghi chú ---
  async annotations(path: string) {
    if (isSecret(path)) return [] as Annotation[]; // không lưu trích dẫn của file bí mật vào DB thường
    const o = ownerFor(path);
    const r = (await (await req(`/api/annotations?path=${encodeURIComponent(path)}${o ? `&owner=${o}` : ""}`)).json()) as Annotation[];
    r.forEach((a) => (a.path = path));
    return r;
  },
  // --- kanban ---
  async boards() {
    return (await req("/api/boards")).json() as Promise<KBoard[]>;
  },
  async createBoard(title: string) {
    return (await req("/api/boards", { method: "POST", headers: JSON_H, body: JSON.stringify({ title }) })).json() as Promise<KBoard>;
  },
  async updateBoard(id: string, b: { title?: string; archived?: boolean; labels?: KLabel[] }) {
    await req(`/api/boards/${id}`, { method: "PATCH", headers: JSON_H, body: JSON.stringify(b) });
  },
  async deleteBoard(id: string) {
    await req(`/api/boards/${id}`, { method: "DELETE" });
  },
  async board(id: string, doneLimit = 10) {
    return (await req(`/api/boards/${id}?done_limit=${doneLimit}`)).json() as Promise<{ board: KBoard; columns: KColumn[]; cards: KCard[] }>;
  },
  async columnCards(id: string, offset: number, limit = 50) {
    return (await req(`/api/columns/${id}/cards?offset=${offset}&limit=${limit}`)).json() as Promise<KCard[]>;
  },
  async createColumn(board: string, title: string, is_done = false) {
    return (await req(`/api/boards/${board}/columns`, { method: "POST", headers: JSON_H, body: JSON.stringify({ title, is_done }) })).json() as Promise<KColumn>;
  },
  async updateColumn(id: string, b: { title?: string; position?: number; is_done?: boolean; is_cancel?: boolean }) {
    await req(`/api/columns/${id}`, { method: "PATCH", headers: JSON_H, body: JSON.stringify(b) });
  },
  async deleteColumn(id: string) {
    await req(`/api/columns/${id}`, { method: "DELETE" });
  },
  async createCard(column_id: string, title: string, parent_id?: string | null) {
    return (await req("/api/cards", { method: "POST", headers: JSON_H, body: JSON.stringify({ column_id, title, parent_id: parent_id ?? null }) })).json() as Promise<KCard>;
  },
  async updateCard(id: string, b: KCardPatch) {
    return (await req(`/api/cards/${id}`, { method: "PATCH", headers: JSON_H, body: JSON.stringify(b) })).json() as Promise<KCard>;
  },
  async card(id: string) {
    return (await req(`/api/cards/${id}`)).json() as Promise<KCard>;
  },
  async deleteCard(id: string) {
    await req(`/api/cards/${id}`, { method: "DELETE" });
  },
  /** Task có thể làm task cha (tìm cả task chưa tải). */
  async parentSearch(board: string, q: string) {
    return (await req(`/api/boards/${board}/parents?q=${encodeURIComponent(q)}`)).json() as Promise<{ id: string; title: string; done: boolean }[]>;
  },
  async linkPreview(url: string) {
    return (await req(`/api/linkpreview?url=${encodeURIComponent(url)}`)).json() as Promise<{ url: string; title: string | null; image: string | null; site: string | null }>;
  },
  async subtasks(id: string) {
    return (await req(`/api/cards/${id}/subtasks`)).json() as Promise<KCard[]>;
  },
  async deckPreview() {
    return (await req("/api/kanban/import/deck")).json() as Promise<DeckPreview[]>;
  },
  async deckApply(board_id: number, parents: Record<number, number | null>, skip_stacks: number[]) {
    return (await req("/api/kanban/import/deck", { method: "POST", headers: JSON_H, body: JSON.stringify({ board_id, parents, skip_stacks }) })).json() as Promise<{ board: string; cards: number; subtasks: number }>;
  },
  // --- chia sẻ ---
  /** owner: mục được chia sẻ cho tôi -> chỉ các share lại do tôi tạo. */
  async shares(path?: string, owner?: string) {
    const q = new URLSearchParams({ ...(path ? { path } : {}), ...(owner ? { owner } : {}) }).toString();
    return (await req(`/api/shares${q ? `?${q}` : ""}`)).json() as Promise<ShareRow[]>;
  },
  /** owner: chia sẻ lại mục người khác chia sẻ cho tôi (quyền ≤ quyền của tôi). */
  async shareWith(path: string, username: string, permission: string, owner?: string) {
    return (await req("/api/shares", { method: "POST", headers: JSON_H, body: JSON.stringify({ path, username, permission, ...(owner ? { owner } : {}) }) })).json() as Promise<ShareRow>;
  },
  async unshare(id: string) {
    await req(`/api/shares/${id}`, { method: "DELETE" });
  },
  async createLink(path: string, password?: string, expires_in_days?: number | null) {
    return (
      await req("/api/shares/link", {
        method: "POST",
        headers: JSON_H,
        body: JSON.stringify({ path, password: password ?? "", expires_in_days: expires_in_days ?? null }),
      })
    ).json() as Promise<ShareRow>;
  },
  async shared() {
    return (await req("/api/shared")).json() as Promise<SharedItem[]>;
  },
  /** Tìm theo tên trong cây được chia sẻ (root = gốc mục được chia sẻ). */
  async sharedSearch(owner: string, root: string, q: string) {
    return (await req(`/api/shared/search?${new URLSearchParams({ owner, root, q })}`)).json() as Promise<Entry[]>;
  },
  async saveCopy(owner: string, path: string, to: string) {
    return (await req("/api/shared/save", { method: "POST", headers: JSON_H, body: JSON.stringify({ owner, path, to }) })).json() as Promise<{ files: number }>;
  },
  /** Tải trực tiếp file được chia sẻ (không qua RAM tab). */
  async sharedDirectUrl(owner: string, path: string): Promise<string> {
    const r = await req("/api/dl", { method: "POST", headers: JSON_H, body: JSON.stringify({ path, owner }) });
    const { token: t } = (await r.json()) as { token: string };
    return `${serverOrigin()}/api/files/${encPath(path)}?dl=${encodeURIComponent(t)}`;
  },
  /** Link tải file qua link công khai (không cần đăng nhập). */
  linkFileUrl(token: string, path: string, pw?: string) {
    return `${serverOrigin()}/api/s/${token}/file/${encPath(path)}${pw ? `?pw=${encodeURIComponent(pw)}` : ""}`;
  },
  async linkMeta(token: string, pw?: string) {
    return (await req(`/api/s/${token}${pw ? `?pw=${encodeURIComponent(pw)}` : ""}`)).json() as Promise<LinkMeta>;
  },
  async linkList(token: string, prefix: string, pw?: string) {
    const q = new URLSearchParams({ prefix, ...(pw ? { pw } : {}) });
    return (await req(`/api/s/${token}/list?${q}`)).json() as Promise<Page>;
  },
  // --- task + habit tracker ---
  async tasks(view: TaskView) {
    return (await req(`/api/tasks?view=${view}`)).json() as Promise<TaskItem[]>;
  },
  /** Thư mục ghim ở sidebar (đồng bộ server). */
  async bookmarks() {
    return (await req("/api/bookmarks")).json() as Promise<string[]>;
  },
  /** Bật/tắt ghim 1 thư mục, trả về danh sách mới. */
  async toggleBookmark(path: string) {
    return (await req("/api/bookmarks", { method: "POST", headers: JSON_H, body: JSON.stringify({ path }) })).json() as Promise<string[]>;
  },
  /** TTS tự động: thư mục theo dõi + tiến độ tạo mp3 theo từng đoạn. */
  async ttsAuto() {
    return (await req("/api/tts/auto")).json() as Promise<TtsAutoStatus>;
  },
  async ttsAutoAdd(path: string) {
    return (await req("/api/tts/auto", { method: "POST", headers: JSON_H, body: JSON.stringify({ path }) })).json() as Promise<TtsAutoStatus>;
  },
  async ttsAutoRemove(path: string) {
    return (await req("/api/tts/auto", { method: "DELETE", headers: JSON_H, body: JSON.stringify({ path }) })).json() as Promise<TtsAutoStatus>;
  },
  /** Tạm dừng / tiếp tục TTS tự động của 1 thư mục (dừng là bỏ ngang đoạn đang tạo). */
  /** Xoá mp3 đã tạo của thư mục đang dừng để tạo lại toàn bộ khi tiếp tục. */
  async ttsAutoRegen(path: string) {
    return (await req("/api/tts/auto/regen", { method: "POST", headers: JSON_H, body: JSON.stringify({ path }) })).json() as Promise<TtsAutoStatus>;
  },
  async ttsAutoPause(path: string, paused: boolean) {
    return (await req("/api/tts/auto/pause", { method: "POST", headers: JSON_H, body: JSON.stringify({ path, paused }) })).json() as Promise<TtsAutoStatus>;
  },
  /** Đổi engine 1 thư mục (chỉ khi đang dừng) hoặc engine mặc định (không truyền path). */
  async setTtsEngine(engine: TtsEngine, path?: string) {
    const st = (await (await req("/api/tts/engine", { method: "POST", headers: JSON_H, body: JSON.stringify({ engine, path }) })).json()) as TtsAutoStatus;
    if (!path) ttsPref = Promise.resolve(engine);
    return st;
  },
  /** Báo file md đang/thôi ở chế độ sửa: đang sửa thì TTS tự động chờ. */
  async ttsEditing(path: string, on: boolean) {
    await req("/api/tts/editing", { method: "POST", headers: JSON_H, body: JSON.stringify({ path, on }) });
  },
  /** Task có hạn trong [from, to) epoch giây, gồm cả task đã xong (lịch tuần). */
  async tasksRange(from: number, to: number) {
    return (await req(`/api/tasks?view=range&from=${from}&to=${to}`)).json() as Promise<TaskItem[]>;
  },
  async habits() {
    return (await req("/api/habits")).json() as Promise<Habit[]>;
  },
  async createHabit(title: string) {
    return (await req("/api/habits", { method: "POST", headers: JSON_H, body: JSON.stringify({ title }) })).json() as Promise<Habit>;
  },
  async updateHabit(id: string, b: { title?: string; archived?: boolean }) {
    return (await req(`/api/habits/${id}`, { method: "PATCH", headers: JSON_H, body: JSON.stringify(b) })).json() as Promise<Habit>;
  },
  async deleteHabit(id: string) {
    await req(`/api/habits/${id}`, { method: "DELETE" });
  },
  async habitCheck(id: string, day: string, done: boolean) {
    return (await req(`/api/habits/${id}/check`, { method: "POST", headers: JSON_H, body: JSON.stringify({ day, done }) })).json() as Promise<Habit>;
  },
  // --- Secret Vault ---
  async secretStatus() {
    return (await req("/api/secret")).json() as Promise<{ exists: boolean; unlocked: boolean; wait: number; idle: number; left: number }>;
  },
  async secretSetup(pin: string) {
    const r = (await (await req("/api/secret/setup", { method: "POST", headers: JSON_H, body: JSON.stringify({ pin }) })).json()) as { token: string; recovery: string };
    setVaultToken(r.token);
    return r.recovery;
  },
  async secretUnlock(b: { pin: string } | { recovery: string }) {
    const r = (await (await req("/api/secret/unlock", { method: "POST", headers: JSON_H, body: JSON.stringify(b) })).json()) as { token: string };
    setVaultToken(r.token);
  },
  async secretLock() {
    if (vaultToken()) await req("/api/secret/lock", { method: "POST" }).catch(() => {});
    setVaultToken(null);
  },
  async secretChangePin(old: string | null, next: string) {
    await req("/api/secret/pin", { method: "POST", headers: JSON_H, body: JSON.stringify({ old, new: next }) });
  },
  async secretNewRecovery(pin: string) {
    return ((await (await req("/api/secret/recovery", { method: "POST", headers: JSON_H, body: JSON.stringify({ pin }) })).json()) as { recovery: string }).recovery;
  },
  async secretDestroy(pin: string) {
    await req("/api/secret", { method: "DELETE", headers: JSON_H, body: JSON.stringify({ pin }) });
    setVaultToken(null);
  },
  /** Mục lục cả vault Obsidian chứa file (null nếu không thuộc vault nào). */
  async vaultOutline(path: string) {
    if (isSecret(path)) return null;
    return (await req(`/api/vault/outline?path=${encodeURIComponent(path)}${ownQ(path, "&")}`)).json() as Promise<VaultOutline | null>;
  },
  /** File nào nhắc tới file này qua [[wikilink]]. */
  async backlinks(path: string) {
    return (await req(`/api/vault/backlinks?path=${encodeURIComponent(path)}`)).json() as Promise<Backlink[]>;
  },
  async allNotes(state?: NoteState) {
    return (await req(`/api/annotations${state ? `?state=${state}` : ""}`)).json() as Promise<Annotation[]>;
  },
  async addAnnotation(b: { path: string; kind: "bookmark" | "note"; anchor: string; quote: string; body?: string }) {
    noSecret(b.path, "Bookmark/ghi chú");
    const owner = ownerFor(b.path);
    const r = await req("/api/annotations", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ ...b, ...(owner ? { owner } : {}) }) });
    const a = (await r.json()) as Annotation;
    a.path = b.path;
    return a;
  },
  async updateAnnotation(id: string, b: { body?: string; state?: NoteState }) {
    const r = await req(`/api/annotations/${id}`, { method: "PATCH", headers: { "Content-Type": "application/json" }, body: JSON.stringify(b) });
    return r.json() as Promise<Annotation>;
  },
  async removeAnnotation(id: string) {
    await req(`/api/annotations/${id}`, { method: "DELETE" });
  },
  // --- git mirror ---
  async gitRepos() {
    return (await req("/api/git")).json() as Promise<GitRepo[]>;
  },
  async gitAdd(b: { url: string; branch: string; folder: string; key: "generate" | "paste" | "none"; private_key?: string; interval_h: number }) {
    const r = await req("/api/git", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(b) });
    return r.json() as Promise<GitRepo>;
  },
  async gitUpdate(id: string, b: { interval_h?: number; branch?: string; url?: string }) {
    const r = await req(`/api/git/${id}`, { method: "PATCH", headers: { "Content-Type": "application/json" }, body: JSON.stringify(b) });
    return r.json() as Promise<GitRepo>;
  },
  async gitSync(id: string) {
    await req(`/api/git/${id}/sync`, { method: "POST" });
  },
  async gitRemove(id: string, files: boolean) {
    await req(`/api/git/${id}?files=${files}`, { method: "DELETE" });
  },
  async trash(secret = false) {
    const r = (await (await req(secret ? "/api/secret/trash" : "/api/trash")).json()) as TrashItem[];
    if (secret) r.forEach((t) => (t.orig_path = sAbs(t.orig_path)));
    return r;
  },
  async config() {
    return (await req("/api/config")).json() as Promise<{ trash_days: number; version: string }>;
  },
  async restore(id: string, secret = false) {
    await req(`${secret ? "/api/secret" : "/api"}/trash/${id}/restore`, { method: "POST" });
  },
  async purge(id: string, secret = false) {
    await req(`${secret ? "/api/secret" : "/api"}/trash/${id}`, { method: "DELETE" });
  },
  async emptyTrash(secret = false) {
    await req(secret ? "/api/secret/trash" : "/api/trash", { method: "DELETE" });
  },
  /** Ném lỗi nếu file không tồn tại (HEAD, không tải nội dung). */
  async exists(path: string) {
    if (pub) return void (await req(pubFile(path), { method: "HEAD" }));
    await req(fileUrl(path) + ownQ(path, "?"), { method: "HEAD" });
  },
  /** Bản cũ của file (mới nhất trước), ts = mtime bản cũ. */
  async versions(path: string) {
    return (await req(`/api/versions?path=${encodeURIComponent(path)}`)).json() as Promise<{ ts: number; size: number }[]>;
  },
  async versionBlob(path: string, ts: number) {
    return (await req(`/api/versions/file?path=${encodeURIComponent(path)}&ts=${ts}`)).blob();
  },
  async restoreVersion(path: string, ts: number) {
    await req("/api/versions/restore", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ path, ts }) });
  },
  async readBlob(path: string) {
    if (pub) return (await req(pubFile(path), undefined, true)).blob();
    return (await req(fileUrl(path) + ownQ(path, "?"), undefined, true)).blob();
  },
  /** Upload đang dở của chính mình (để resume): cùng vùng, path và size. */
  async uploadActive(path: string, size: number, mtime: number, owner?: string) {
    const q = new URLSearchParams({ path, size: String(size), mtime: String(mtime), ...(owner ? { owner } : {}) });
    const r = await req(`/api/files/uploads/active?${q}`);
    return r.json() as Promise<{ id: string; received: number; size: number } | null>;
  },
  /** Chunked upload 8MB tuần tự + resume: rớt mạng/F5 xong gửi lại cùng file là chạy tiếp từ chỗ dở. */
  async upload(path: string, data: Blob, onProgress?: (done: number) => void, owner?: string, signal?: AbortSignal) {
    const json = { "Content-Type": "application/json" };
    owner = ownerFor(path, owner);
    const up = isSecret(path) ? "/api/secret/uploads" : "/api/files/uploads";
    const rel = isSecret(path) ? sRel(path) : path;
    let id = "";
    let off = 0;
    // chỉ resume File thật (có mtime): cùng path+size+mtime mới coi là cùng nội dung
    const mtime = data instanceof File ? Math.floor(data.lastModified / 1000) : undefined;
    try {
      const a = isSecret(path) || mtime === undefined ? null : await this.uploadActive(rel, data.size, mtime, owner);
      if (a && a.received > 0 && a.received < data.size) {
        id = a.id;
        off = a.received;
        onProgress?.(off);
      }
    } catch {
      /* không có gì để resume */
    }
    if (!id) {
      const init = await req(up, {
        method: "POST",
        headers: json,
        body: JSON.stringify({
          path: rel,
          size: data.size,
          mtime,
          ...(owner ? { owner } : {}),
        }),
      });
      id = ((await init.json()) as { id: string }).id;
    }
    const CHUNK = 8 * 1024 * 1024;
    const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));
    for (; off < data.size; ) {
      signal?.throwIfAborted();
      try {
        await req(`${up}/${id}?offset=${off}`, { method: "PUT", body: data.slice(off, off + CHUNK), signal });
        off = Math.min(off + CHUNK, data.size);
        onProgress?.(off);
      } catch (e) {
        const msg = String((e as Error)?.message ?? e);
        if (msg.includes("unauthorized") || signal?.aborted) throw e;
        // lệch offset hoặc lỗi mạng: hỏi server đang nhận tới đâu rồi gửi tiếp (tối đa 5 lần)
        let waited = 0;
        for (let i = 0; i < 5; i++) {
          await sleep(500 * (i + 1));
          try {
            const st = (await (await req(`${up}/${id}`)).json()) as { received: number };
            if (st.received !== off) {
              off = st.received;
              onProgress?.(off);
            }
            break;
          } catch {
            waited++;
          }
        }
        if (waited >= 5) throw e;
      }
    }
    signal?.throwIfAborted();
    await req(`${up}/${id}/complete`, { method: "POST" });
  },
  /** Nhiều file nhỏ (≤1MB) trong 1 request: [u32 LE độ dài header][header JSON][bytes nối liền]. Kết quả theo thứ tự. */
  /** Hỏi server file cùng nội dung đã có chưa: same = đúng chỗ rồi, copied = server tự chép từ file trùng. */
  async dedup(path: string, size: number, sha256: string) {
    return (await req("/api/files/dedup", { method: "POST", headers: JSON_H, body: JSON.stringify({ path, size, sha256 }) })).json() as Promise<{ status: "same" | "copied" | "none"; from?: string }>;
  },
  async uploadBatch(files: { path: string; data: Blob }[], owner?: string) {
    const head = new TextEncoder().encode(
      JSON.stringify({
        owner,
        files: files.map((f) => ({ path: f.path, size: f.data.size, mtime: f.data instanceof File ? Math.floor(f.data.lastModified / 1000) : undefined })),
      }),
    );
    const len = new Uint8Array(4);
    new DataView(len.buffer).setUint32(0, head.length, true);
    const r = await req("/api/files/uploads/batch", { method: "POST", headers: { "Content-Type": "application/octet-stream" }, body: new Blob([len, head, ...files.map((f) => f.data)]) });
    return (await r.json()) as { path: string; ok: boolean; error?: string }[];
  },
  async readText(path: string) {
    if (pub) return (await req(pubUrl("text", { path }), undefined, true)).text();
    const r = await req(fileUrl(path) + ownQ(path, "?"), undefined, true);
    return r.text();
  },
  /** Link tải cả thư mục thành zip (stream trực tiếp, không qua RAM). */
  zipDownloadUrl(path: string, owner?: string) {
    return this.zipPickUrl(path, [], owner);
  },
  /** Zip các mục đã chọn (picks) trong thư mục `path`; picks rỗng = cả thư mục. */
  zipPickUrl(path: string, picks: string[], owner?: string) {
    if (pub) {
      const u = new URLSearchParams(pubUrl("zip", { prefix: path }).split("?")[1]);
      picks.forEach((p) => u.append("p", p));
      return `${serverOrigin()}/api/s/${pub.token}/zip?${u}`;
    }
    owner = ownerFor(path, owner);
    const u = new URLSearchParams({ path, t: token() ?? "", ...(owner ? { owner } : {}) });
    picks.forEach((p) => u.append("p", p));
    return `${serverOrigin()}/api/zip/download?${u}`;
  },
  /** Link tải trực tiếp (token 10 phút, chỉ cho file này): trình duyệt stream xuống đĩa, không qua RAM. */
  async directDownloadUrl(path: string): Promise<string> {
    if (pub) return serverOrigin() + pubFile(path);
    if (isSecret(path)) return `${this.streamUrl(path)}&download=1`;
    const owner = ownerFor(path);
    const r = await req("/api/dl", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ path, ...(owner ? { owner } : {}) }) });
    const { token: t } = (await r.json()) as { token: string };
    return `${serverOrigin()}/api/files/${encPath(path)}?dl=${encodeURIComponent(t)}`;
  },
};

/** djb2 — đủ để phát hiện "md đã sửa" cho banner stale. */
export function hashText(s: string): string {
  let h = 5381;
  for (let i = 0; i < s.length; i++) h = ((h << 5) + h + s.charCodeAt(i)) | 0;
  return (h >>> 0).toString(16);
}

export type TtsEngine = "vieneu" | "vifast" | "zerotts" | "edge";
export interface TtsAutoStatus {
  watches: { path: string; paused: boolean; engine: TtsEngine; files: number; scanning: number; editing: number; total: number; done: number; rate: number }[];
  /** [file đang tạo, đoạn thứ mấy] */
  current: [string, number] | null;
  default_engine: TtsEngine;
}

const audioCache = new Map<string, string>();
/** Engine mặc định của user (Cài đặt > TTS), hỏi server 1 lần. */
let ttsPref: Promise<TtsEngine> | null = null;

export async function speak(text: string, provider?: "auto" | "edge" | "google" | TtsEngine, signal?: AbortSignal): Promise<string> {
  // Qua backend proxy (/api/tts/*) để chạy được trên domain public,
  // không cần mở port 8016 ra ngoài.
  if (!provider && !pub && token()) {
    ttsPref ??= req("/api/tts/engine").then((r) => r.json()).then((j: { engine: TtsEngine }) => j.engine).catch(() => {
      ttsPref = null;
      return "vieneu" as TtsEngine;
    });
    provider = await ttsPref;
  }
  // server trả luôn mp3 đã lưu (của engine nào cũng được), chỉ tạo mới khi đoạn chưa có
  const key = `${provider ?? "auto"}|${hashText(text)}`;
  const hit = audioCache.get(key);
  if (hit) return hit;
  const t = token();
  // link công khai: đọc qua link (không cần đăng nhập), cache mp3 phía server dùng chung với mọi người
  const ep = pub ? pubUrl("tts") : "/api/tts/synthesize";
  const r = await fetch(serverOrigin() + ep, {
    method: "POST",
    headers: { "Content-Type": "application/json", ...(t ? { Authorization: `Bearer ${t}` } : {}) },
    body: JSON.stringify({ text, provider: provider ?? "auto" }),
    signal,
  });
  if (!r.ok) throw new Error("tts failed");
  const url = URL.createObjectURL(await r.blob());
  audioCache.set(key, url);
  return url;
}
