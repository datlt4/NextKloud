"""MkDocs build service: nhận tar (manifest.json + src/...), trả tar của site đã build.

POST /build  body=tar  ->  tar (site)
manifest: {"title": str, "root": "<thư mục được chọn so với gốc src, '' nếu là gốc>", "refs": {md_path: {raw: asset_path}}}
"""
import io
import json
import os
import posixpath
import shutil
import subprocess
import tarfile
import tempfile
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

from convert import Ctx, convert

HERE = os.path.dirname(os.path.abspath(__file__))
KATEX = os.environ.get("KATEX_DIR", "/opt/katex")
LOCK = threading.Lock()  # build lần lượt: mkdocs ngốn CPU/RAM
MAX_BODY = 1 << 30

YML = """site_name: {name}
docs_dir: docs
site_dir: site
use_directory_urls: false
theme:
  name: material
  font: false
  language: {lang}
  palette:
    - scheme: slate
      toggle: {{icon: material/brightness-4, name: Light}}
    - scheme: default
      toggle: {{icon: material/brightness-7, name: Dark}}
  features: [navigation.top, search.highlight, content.code.copy, toc.follow]
plugins: [search]
extra: {{generator: false}}
markdown_extensions:
  - admonition
  - attr_list
  - def_list
  - footnotes
  - md_in_html
  - nl2br
  - tables
  - toc:
      permalink: true
      slugify: !!python/object/apply:pymdownx.slugs.slugify {{kwds: {{case: lower}}}}
  - pymdownx.arithmatex: {{generic: true}}
  - pymdownx.details
  - pymdownx.highlight
  - pymdownx.inlinehilite
  - pymdownx.mark
  - pymdownx.superfences
  - pymdownx.tasklist: {{custom_checkbox: true}}
  - pymdownx.tilde
extra_css: [_nk/katex/katex.min.css, _nk/nk.css]
extra_javascript: [_nk/katex/katex.min.js, _nk/katex/contrib/auto-render.min.js, _nk/nk-init.js, _nk/nk-tts.js]
"""


def build(tar_bytes: bytes) -> bytes:
    with tempfile.TemporaryDirectory() as tmp:
        src = os.path.join(tmp, "src")
        with tarfile.open(fileobj=io.BytesIO(tar_bytes)) as t:
            t.extractall(tmp, filter="data")
        man = json.load(open(os.path.join(tmp, "manifest.json"), encoding="utf-8"))
        root = man.get("root", "").strip("/")
        title = man.get("title") or "Docs"
        refs = man.get("refs", {})
        docs = os.path.join(tmp, "docs")
        os.makedirs(docs)
        mds = []
        for dp, _, fns in os.walk(src):
            for fn in fns:
                p = posixpath.relpath(os.path.join(dp, fn), src).replace(os.sep, "/")
                if Ctx.is_md(p) and (not root or p.startswith(root + "/")):
                    mds.append(p)
        ctx = Ctx(root, mds)
        for p in sorted(mds):
            text = open(os.path.join(src, p), encoding="utf-8", errors="replace").read()
            dest = os.path.join(docs, ctx.docs(p))
            os.makedirs(os.path.dirname(dest), exist_ok=True)
            with open(dest, "w", encoding="utf-8") as f:
                f.write(convert(text, p, ctx, refs.get(p, {})))
        # ảnh/asset: giữ vị trí tương đối (trong root) hoặc dồn vào _assets/ (ngoài root)
        assets = {a for m in refs.values() for a in m.values()}
        for a in assets:
            s = os.path.join(src, a)
            if os.path.isfile(s):
                d = os.path.join(docs, ctx.docs(a))
                os.makedirs(os.path.dirname(d), exist_ok=True)
                shutil.copyfile(s, d)
        if not any(f in ("index.md", "README.md") for f in os.listdir(docs)):
            tops = sorted(m for m in (ctx.docs(p) for p in mds))
            lines = [f"# {title}", ""] + [f"- [{os.path.splitext(posixpath.basename(m))[0]}]({m.replace(' ', '%20')})" for m in tops]
            open(os.path.join(docs, "index.md"), "w", encoding="utf-8").write("\n".join(lines) + "\n")
        nk = os.path.join(docs, "_nk")
        os.makedirs(nk)
        for f in os.listdir(os.path.join(HERE, "assets")):
            shutil.copyfile(os.path.join(HERE, "assets", f), os.path.join(nk, f))
        if os.path.isdir(KATEX):
            shutil.copytree(KATEX, os.path.join(nk, "katex"), ignore=lambda d, names: [
                n for n in names if n.endswith((".md", ".mjs", ".ttf", ".woff")) or n in ("katex.js", "katex.css") or (os.path.basename(d) == "contrib" and n != "auto-render.min.js")
            ])
        lang = "vi" if any(ord(c) > 0x100 for c in title + "".join(mds)) else "en"
        open(os.path.join(tmp, "mkdocs.yml"), "w", encoding="utf-8").write(YML.format(name=json.dumps(title, ensure_ascii=False), lang=lang))
        r = subprocess.run(["mkdocs", "build", "-q"], cwd=tmp, capture_output=True, text=True, timeout=1800)
        if r.returncode != 0:
            raise RuntimeError((r.stderr or r.stdout)[-2000:])
        out = io.BytesIO()
        with tarfile.open(fileobj=out, mode="w") as t:
            site = os.path.join(tmp, "site")
            for dp, _, fns in os.walk(site):
                for fn in fns:
                    full = os.path.join(dp, fn)
                    t.add(full, arcname=posixpath.relpath(full, site).replace(os.sep, "/"))
        return out.getvalue()


class H(BaseHTTPRequestHandler):
    def do_GET(self):
        self.send_response(200 if self.path == "/health" else 404)
        self.end_headers()

    def do_POST(self):
        if self.path != "/build":
            return self.send_error(404)
        n = int(self.headers.get("Content-Length", "0"))
        if n <= 0 or n > MAX_BODY:
            return self.send_error(413)
        body = self.rfile.read(n)
        try:
            with LOCK:
                out = build(body)
        except Exception as e:  # noqa: BLE001
            msg = str(e).encode()
            self.send_response(500)
            self.send_header("Content-Length", str(len(msg)))
            self.end_headers()
            self.wfile.write(msg)
            return
        self.send_response(200)
        self.send_header("Content-Type", "application/x-tar")
        self.send_header("Content-Length", str(len(out)))
        self.end_headers()
        self.wfile.write(out)

    def log_message(self, fmt, *a):
        print(fmt % a, flush=True)


if __name__ == "__main__":
    ThreadingHTTPServer(("0.0.0.0", int(os.environ.get("PORT", "8017"))), H).serve_forever()
