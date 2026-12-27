// Inline stroke icons (24x24) — không thêm dep/font icon.
const P: Record<string, string> = {
  folder: "M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z",
  file: "M14 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8zM14 3v5h5",
  image: "M5 4h14a1 1 0 0 1 1 1v14a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1V5a1 1 0 0 1 1-1zM4 16l5-5 4 4 3-3 4 4M15.5 8.5h.01",
  video: "M4 6h11a1 1 0 0 1 1 1v10a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1V7a1 1 0 0 1 1-1zM16 10l5-3v10l-5-3",
  music: "M9 18V5l11-2v13M9 18a3 3 0 1 1-6 0 3 3 0 0 1 6 0zM20 16a3 3 0 1 1-6 0 3 3 0 0 1 6 0z",
  archive: "M4 4h16v4H4zM5 8v11a1 1 0 0 0 1 1h12a1 1 0 0 0 1-1V8M10 12h4",
  book: "M4 19.5A2.5 2.5 0 0 1 6.5 17H20V3H6.5A2.5 2.5 0 0 0 4 5.5zM4 19.5A2.5 2.5 0 0 0 6.5 22H20v-5",
  text: "M14 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8zM14 3v5h5M9 13h6M9 17h6",
  code: "M8 8l-5 4 5 4M16 8l5 4-5 4M14 4l-4 16",
  split: "M4 5h16v14H4zM12 5v14",
  home: "M3 11l9-8 9 8M5 10v10h14V10",
  upload: "M12 16V4M7 9l5-5 5 5M4 20h16",
  plus: "M12 5v14M5 12h14",
  minus: "M5 12h14",
  grid: "M4 4h7v7H4zM13 4h7v7h-7zM4 13h7v7H4zM13 13h7v7h-7z",
  list: "M8 6h13M8 12h13M8 18h13M3 6h.01M3 12h.01M3 18h.01",
  search: "M11 18a7 7 0 1 0 0-14 7 7 0 0 0 0 14zM21 21l-5-5",
  expand: "M4 9V4h5M20 9V4h-5M4 15v5h5M20 15v5h-5",
  compress: "M9 4v5H4M15 4v5h5M9 20v-5H4M15 20v-5h5",
  menu: "M4 6h16M4 12h16M4 18h16",
  more: "M5 12h.01M12 12h.01M19 12h.01",
  chevron: "M9 6l6 6-6 6",
  down: "M6 9l6 6 6-6",
  palette: "M12 3a9 9 0 1 0 0 18c1 0 1.5-.7 1.5-1.5 0-.4-.2-.8-.4-1.1-.3-.3-.4-.6-.4-1 0-.8.7-1.4 1.5-1.4H16a5 5 0 0 0 5-5c0-4.4-4-8-9-8zM7.5 11h.01M10.5 7.5h.01M15 7.5h.01",
  logout: "M9 21H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h4M16 17l5-5-5-5M21 12H9",
  trash: "M3 6h18M8 6V4h8v2M6 6l1 14h10l1-14",
  download: "M12 4v12M7 11l5 5 5-5M4 20h16",
  close: "M6 6l12 12M18 6L6 18",
  back: "M15 18l-6-6 6-6",
  next: "M9 6l6 6-6 6",
  cloud: "M7 18h10a4 4 0 0 0 .5-8A6 6 0 0 0 6 9.5 4.3 4.3 0 0 0 7 18z",
  listen: "M11 5l-5 4H3v6h3l5 4V5zM15.5 8.5a5 5 0 0 1 0 7M18.4 5.6a9 9 0 0 1 0 12.8",
  pause: "M9 5v14M15 5v14",
  check: "M5 12l5 5 9-10",
  // viên đá nhiều mặt kiểu logo Obsidian
  mkdocs: "M14.2 5.2a2.2 2.2 0 1 1-4.4 0 2.2 2.2 0 0 1 4.4 0zM3 9.5v9.5l9 3 9-3V9.5l-9 4.5zM12 14v8",
  obsidian: "M12 2.5l6.5 5-1.8 9.5L12 21.5l-5.6-4.2L5 8.2zM12 2.5l-2.2 8.3L12 21.5M9.8 10.8l8.7-3.3M9.8 10.8L5 8.2M9.8 10.8l6.9 6.2",
  bookmark: "M6 3h12v18l-6-4.5L6 21z",
  note: "M4 4h16v12H9l-5 4zM8 8.5h8M8 12h5",
  play: "M8 5.5v13l10.5-6.5z",
  toc: "M4 6h2M9 6h11M4 12h2M11 12h9M4 18h2M11 18h9",
  edit: "M4 20h4L19 9l-4-4L4 16zM13.5 6.5l4 4",
  move: "M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2zM10 13h6M13 10l3 3-3 3",
  folderPlus: "M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2zM12 10v6M9 13h6",
  kanban: "M4 4h4v16H4zM10 4h4v10h-4zM16 4h4v6h-4z",
  calendar: "M4 6h16v14H4zM4 10h16M8 3v4M16 3v4",
  history: "M3 12a9 9 0 1 0 3-6.7M3 4v4h4M12 7v5l3 3",
  refresh: "M21 12a9 9 0 1 1-3-6.7M21 4v4h-4",
  sub: "M6 4v10a3 3 0 0 0 3 3h9M15 14l3 3-3 3",
  clip: "M21 11l-8.5 8.5a5 5 0 0 1-7-7L14 4a3.5 3.5 0 0 1 5 5l-8.5 8.5a2 2 0 0 1-3-3L15 7",
  copy: "M9 9h11v11H9zM5 15H4V4h11v1",
  eye: "M1 12s4-7 11-7 11 7 11 7-4 7-11 7S1 12 1 12zM12 15a3 3 0 1 0 0-6 3 3 0 0 0 0 6z",
  eyeoff: "M17.9 17.9A10.9 10.9 0 0 1 12 19C5 19 1 12 1 12a18 18 0 0 1 5-5.9M9.9 5.1A10 10 0 0 1 12 5c7 0 11 7 11 7a18 18 0 0 1-2.2 3.2M1 1l22 22M14.1 14.1a3 3 0 1 1-4.2-4.2",
  lock: "M5 11h14v10H5zM8 11V7a4 4 0 0 1 8 0v4",
  key: "M15.5 7.5a3.5 3.5 0 1 1-7 0 3.5 3.5 0 0 1 7 0zM12 11v10M12 15h3M12 18h2",
  user: "M20 21v-1.5A4.5 4.5 0 0 0 15.5 15h-7A4.5 4.5 0 0 0 4 19.5V21M12 11a4 4 0 1 0 0-8 4 4 0 0 0 0 8z",
  server: "M4 4h16v6H4zM4 14h16v6H4zM8 7h.01M8 17h.01",
  settings: "M12 15a3 3 0 1 0 0-6 3 3 0 0 0 0 6zM19.4 15a1.7 1.7 0 0 0 .3 1.8l.1.1a2 2 0 1 1-2.8 2.8l-.1-.1a1.7 1.7 0 0 0-1.8-.3 1.7 1.7 0 0 0-1 1.5V21a2 2 0 1 1-4 0v-.1a1.7 1.7 0 0 0-1.1-1.5 1.7 1.7 0 0 0-1.8.3l-.1.1a2 2 0 1 1-2.8-2.8l.1-.1a1.7 1.7 0 0 0 .3-1.8 1.7 1.7 0 0 0-1.5-1H3a2 2 0 1 1 0-4h.1a1.7 1.7 0 0 0 1.5-1.1 1.7 1.7 0 0 0-.3-1.8l-.1-.1a2 2 0 1 1 2.8-2.8l.1.1a1.7 1.7 0 0 0 1.8.3H9a1.7 1.7 0 0 0 1-1.5V3a2 2 0 1 1 4 0v.1a1.7 1.7 0 0 0 1 1.5 1.7 1.7 0 0 0 1.8-.3l.1-.1a2 2 0 1 1 2.8 2.8l-.1.1a1.7 1.7 0 0 0-.3 1.8V9a1.7 1.7 0 0 0 1.5 1H21a2 2 0 1 1 0 4h-.1a1.7 1.7 0 0 0-1.5 1z",
  users: "M16 20v-1.5A3.5 3.5 0 0 0 12.5 15h-5A3.5 3.5 0 0 0 4 18.5V20M10 11a3.5 3.5 0 1 0 0-7 3.5 3.5 0 0 0 0 7zM20 20v-1.5a3.5 3.5 0 0 0-2.5-3.35M15.5 4.2a3.5 3.5 0 0 1 0 6.6",
};

export function Icon(props: { name: string; size?: number; class?: string }) {
  return (
    <svg
      class={props.class ?? "ic"}
      width={props.size ?? 18}
      height={props.size ?? 18}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      stroke-width="1.8"
      stroke-linecap="round"
      stroke-linejoin="round"
      aria-hidden="true"
    >
      <path d={P[props.name] ?? P.file} />
    </svg>
  );
}

const KINDS: [RegExp, string, string][] = [
  [/\.(png|jpe?g|gif|webp|avif|bmp|svg|heic)$/i, "image", "#22c55e"],
  [/\.(mp4|mkv|webm|mov|avi|m4v)$/i, "video", "#f43f5e"],
  [/\.(mp3|flac|wav|ogg|m4a|opus)$/i, "music", "#a855f7"],
  [/\.(zip|rar|7z|tar|gz|xz|bz2)$/i, "archive", "#f59e0b"],
  [/\.(epub|mobi|azw3|fb2|cbz)$/i, "book", "#14b8a6"],
  [/\.pdf$/i, "text", "#ef4444"],
  [/\.(docx?|odt|rtf)$/i, "text", "#3b82f6"],
  [/\.(xlsx?|ods|csv)$/i, "text", "#16a34a"],
  [/\.(pptx?|odp)$/i, "text", "#ea580c"],
  [/\.(md|txt)$/i, "text", "#94a3b8"],
  [/\.(drawio|excalidraw|whiteboard)$/i, "image", "#f97316"],
  [/\.(rs|ts|tsx|js|py|c|cpp|h|go|java|json|ya?ml|toml|sh|html|css)$/i, "code", "#38bdf8"],
];

/** Thư mục chứa vault (mặc định của mirror git) và các vault con trực tiếp. */
export const VAULTS = "Obsidian Vaults";

export function kindOf(name: string, isDir: boolean, path = ""): { icon: string; color: string } {
  if (isDir) {
    if (name.endsWith("-mkdocs")) return { icon: "mkdocs", color: "#5b7cfa" };
    const vault = path === VAULTS || (path.startsWith(VAULTS + "/") && !path.slice(VAULTS.length + 1).includes("/"));
    return vault ? { icon: "obsidian", color: "#7c3aed" } : { icon: "folder", color: "#e07a45" };
  }
  for (const [re, icon, color] of KINDS) if (re.test(name)) return { icon, color };
  return { icon: "file", color: "#94a3b8" };
}

export function ext(name: string): string {
  const i = name.lastIndexOf(".");
  return i > 0 ? name.slice(i + 1).toUpperCase().slice(0, 4) : "";
}
