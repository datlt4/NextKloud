"""Obsidian markdown -> markdown chuẩn cho MkDocs (ảnh/wikilink/callout/block id)."""
import posixpath
import re
from urllib.parse import quote, unquote

from pymdownx.slugs import slugify as _slugify

slug = _slugify(case="lower")
IMG = re.compile(r"\.(png|jpe?g|gif|webp|avif|bmp|svg)$", re.I)
FENCE = re.compile(r"^(\s*)(`{3,}|~{3,})")
INLINE = re.compile(r"(`+)(?:(?!\1).)+?\1|\$\$[\s\S]+?\$\$|(?<![\\$])\$(?!\s)[^\n$]+?(?<!\s)\$(?!\d)")
CALL = re.compile(r"^>\s*\[!([\w-]+)\]([+-]?)\s*(.*)$")
BLOCK_ID = re.compile(r"(?:^|\s)\^([A-Za-z0-9-]+)\s*$")


def rel(cur_docs: str, target_docs: str) -> str:
    return quote(posixpath.relpath(target_docs, posixpath.dirname(cur_docs) or "."), safe="/#()")


class Ctx:
    """root = thư mục được chọn (so với gốc scope); md = mọi md trong root; refs = {raw: asset path}."""

    def __init__(self, root: str, md_paths: list[str]):
        self.root = root
        self.md = md_paths
        self.by_name: dict[str, list[str]] = {}
        for p in md_paths:
            self.by_name.setdefault(posixpath.basename(p)[:-3].lower() if p.lower().endswith(".md") else posixpath.splitext(posixpath.basename(p))[0].lower(), []).append(p)

    def docs(self, p: str) -> str:
        if not self.root:
            return p if self.is_md(p) else f"_assets/{p}"
        if p.startswith(self.root + "/"):
            return p[len(self.root) + 1:]
        return f"_assets/{p}"

    @staticmethod
    def is_md(p: str) -> bool:
        return p.lower().endswith((".md", ".markdown"))

    def find_md(self, cur: str, target: str) -> str | None:
        t = unquote(target).strip().strip("/")
        if not t:
            return None
        name = re.sub(r"\.(md|markdown)$", "", t, flags=re.I)
        cands = self.by_name.get(posixpath.basename(name).lower(), [])
        if not cands:
            return None
        want = name.lower()
        exact = [c for c in cands if re.sub(r"\.(md|markdown)$", "", c, flags=re.I).lower().endswith(want)]
        pool = exact or cands
        d = posixpath.dirname(cur)

        def dist(c: str) -> tuple[int, int]:
            a, b = d.split("/"), posixpath.dirname(c).split("/")
            i = 0
            while i < min(len(a), len(b)) and a[i] == b[i]:
                i += 1
            return (len(a) - i + len(b) - i, len(c))

        return min(pool, key=dist)


def _split_code(text: str):
    """Tách các đoạn (code?, text): fence ``` / ~~~ nguyên khối."""
    out, buf, fence = [], [], None
    for line in text.split("\n"):
        m = FENCE.match(line)
        if fence is None and m:
            if buf:
                out.append((False, "\n".join(buf)))
            buf, fence = [line], m.group(2)[0] * len(m.group(2))
        elif fence is not None:
            buf.append(line)
            if m and m.group(2).startswith(fence) and line.strip().strip(fence[0]) == "":
                out.append((True, "\n".join(buf)))
                buf, fence = [], None
        else:
            buf.append(line)
    if buf:
        out.append((fence is not None, "\n".join(buf)))
    return out


def _protect(text: str, stash: list[str]) -> str:
    def f(m):
        stash.append(m.group(0))
        return f"\x00{len(stash) - 1}\x00"

    return INLINE.sub(f, text)


def _wiki(text: str, cur: str, ctx: Ctx, refs: dict[str, str]) -> str:
    cdocs = ctx.docs(cur)

    def embed(m):
        inside = m.group(1)
        parts = inside.split("|")
        target = parts[0]
        file, _, head = target.partition("#")
        file = file.strip()
        opts = [p.strip() for p in parts[1:]]
        if IMG.search(file):
            a = refs.get(file)
            if not a:
                return f"*{posixpath.basename(file)}*"
            size = next((o for o in opts if re.fullmatch(r"\d+(x\d+)?", o)), "")
            alt = next((o for o in opts if o and o != size), posixpath.splitext(posixpath.basename(file))[0])
            attr = ""
            if size:
                w, _, h = size.partition("x")
                attr = '{ width="%s"%s }' % (w, f' height="{h}"' if h else "")
            return f"![{alt}]({rel(cdocs, ctx.docs(a))}){attr}"
        md = ctx.find_md(cur, file)
        label = posixpath.splitext(posixpath.basename(file))[0] or head
        if md:
            return f"[{label}]({rel(cdocs, ctx.docs(md))}{'#' + slug(head, '-') if head and not head.startswith('^') else ''})"
        return label

    text = re.sub(r"!\[\[([^\]]+)\]\]", embed, text)

    def link(m):
        t, h, a = (m.group(1) or "").strip(), m.group(2), m.group(3)
        h = (h or "").strip()
        anchor = ("#" + h[1:]) if h.startswith("^") else ("#" + slug(h, "-") if h else "")
        if not t:
            return f"[{a or h.lstrip('^')}]({anchor})" if anchor else (a or "")
        if IMG.search(t):
            p = refs.get(t)
            return f"[{a or posixpath.basename(t)}]({rel(cdocs, ctx.docs(p))})" if p else (a or t)
        md = ctx.find_md(cur, t)
        label = a if a else (posixpath.splitext(posixpath.basename(t))[0] + (f" › {h.lstrip('^')}" if h else ""))
        return f"[{label}]({rel(cdocs, ctx.docs(md))}{anchor})" if md else label

    return re.sub(r"\[\[([^\]|#]*)(?:#([^\]|]*))?(?:\|([^\]]*))?\]\]", link, text)


def _std_images(text: str, cur: str, ctx: Ctx, refs: dict[str, str]) -> str:
    cdocs = ctx.docs(cur)

    def f(m):
        raw = m.group(2)
        key = raw[1:-1] if raw.startswith("<") else raw
        p = refs.get(key)
        if not p:
            return m.group(0)
        return f"{m.group(1)}({rel(cdocs, ctx.docs(p))}{m.group(3) or ''})"

    return re.sub(r"(!?\[[^\]]*\])\(\s*(<[^>]+>|[^)\s]+)(\s+\"[^\"]*\")?\s*\)", f, text)


def _lines(text: str) -> str:
    """Block id, #tag đầu dòng, callout -> admonition."""
    src = text.split("\n")
    out: list[str] = []
    i = 0
    while i < len(src):
        line = src[i]
        m = CALL.match(line)
        if m:
            typ, fold, title = m.group(1).lower(), m.group(2), m.group(3).strip()
            body = []
            i += 1
            while i < len(src) and src[i].startswith(">"):
                body.append(re.sub(r"^>\s?", "", src[i]))
                i += 1
            mark = {"": "!!!", "-": "???", "+": "???+"}[fold]
            out.append(f'{mark} {typ}' + (f' "{title}"' if title else ""))
            out.extend(("    " + b) if b.strip() else "" for b in _lines("\n".join(body)).split("\n"))
            out.append("")
            continue
        b = BLOCK_ID.search(line)
        if b and not line.lstrip().startswith((">", "|")):
            bid = b.group(1)
            core = line[: b.start()].rstrip()
            if core.lstrip().startswith("#"):
                line = f"{core} {{ #{bid} }}"
            elif re.match(r"\s*([-*+]|\d+[.)])\s", core) or not core.strip():
                line = core
            else:
                out.append(core)
                out.append(f"{{ #{bid} }}")
                i += 1
                continue
        if re.match(r"#[^\s#]", line):
            line = "\\" + line
        if re.match(r"\s*([-*+]|\d+[.)])\s", line) and out and out[-1].strip() and not re.match(r"\s*([-*+]|\d+[.)])\s|\s{2,}\S", out[-1]):
            out.append("")
        out.append(line)
        i += 1
    return "\n".join(out)


def convert(text: str, cur: str, ctx: Ctx, refs: dict[str, str]) -> str:
    text = text.replace("\r\n", "\n")
    if text.startswith("---\n"):
        end = text.find("\n---", 4)
        if end > 0:
            text = text[text.find("\n", end + 1) + 1 if text.find("\n", end + 1) > 0 else len(text):]
    out = []
    for is_code, seg in _split_code(text):
        if is_code:
            out.append("\n" + seg + "\n")
            continue
        stash: list[str] = []
        seg = re.sub(r"%%[\s\S]*?%%", "", seg)
        seg = _protect(seg, stash)
        seg = _wiki(seg, cur, ctx, refs)
        seg = _std_images(seg, cur, ctx, refs)
        seg = _lines(seg)
        seg = re.sub(r"\x00(\d+)\x00", lambda m: stash[int(m.group(1))], seg)
        out.append(seg)
    return "\n".join(out)
