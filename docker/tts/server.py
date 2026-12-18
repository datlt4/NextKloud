"""NextKloud TTS: VienEU / ViFastTts (tiếng Việt, giọng Ngọc Huyền) + edge-tts (Microsoft), google dự phòng.

POST /synthesize {"text": "...", "voice"?: "vi-VN-HoaiMyNeural", "rate"?: "+0%", "provider"?: "vieneu", "reuse"?: true}
  -> mp3 (cache theo hash nội dung). Không truyền voice = tự nhận EN/VI/ZH.
  provider "vieneu" (= "auto", mặc định) | "vifast" | "zerotts" | "edge": engine ưu tiên cho tiếng Việt; ngôn ngữ khác luôn edge.
    VienEU/ViFast lỗi -> rớt edge; edge lỗi -> google và ngược lại ("google": google trước).
  reuse: true = đoạn đã có mp3 của engine kia thì trả luôn. Mặc định chỉ true khi provider "auto"; chọn engine cụ thể thì phát/tạo đúng engine đó.
GET  /detect?q=...     -> {"language": "vi"}
GET  /voices           -> map ngôn ngữ -> voice mặc định
GET  /health           -> {"status": "ok"}
"""
import asyncio
import base64
import hashlib
import io
import json
import os
import re
import urllib.request
import wave

from fastapi import FastAPI, HTTPException
from fastapi.middleware.cors import CORSMiddleware
from fastapi.responses import FileResponse
from pydantic import BaseModel

DATA = os.environ.get("TTS_DATA", "/data")
DEFAULT_RATE = os.environ.get("TTS_RATE", "+0%")
# Adapter VienEU (Gradio) trên mini PC: trong stack nextkloud gọi qua tên service,
# chạy lẻ ngoài docker thì dùng local của máy đó.
VIENEU_URL = os.environ.get("VIENEU_URL", "http://127.0.0.1:7861").rstrip("/")
VIENEU_VOICE = os.environ.get("VIENEU_VOICE", "Ngọc Huyền")
# ViFastTts (ONNX CPU, Ngọc Huyền) sau nginx chia việc nhiều máy: không khóa, chạy song song được.
VIFAST_URL = os.environ.get("VIFAST_URL", "http://127.0.0.1:7862").rstrip("/")
# ZeroTTS (giọng Mai Chi) chỉ chạy trên GPU của PC (docker/zerotts), qua nginx film-sub; tự cắt text dài và đọc tuần tự.
ZEROTTS_URL = os.environ.get("ZEROTTS_URL", "http://127.0.0.1:7864").rstrip("/")
ZEROTTS_VOICE = os.environ.get("ZEROTTS_VOICE", "maichi")
# Adapter xử lý tuần tự 1 job/lúc: khóa chung để request sau chờ request trước.
_vieneu_lock = asyncio.Lock()
# Cache mp3 giới hạn dung lượng: quá thì xoá file lâu không nghe nhất (LRU theo mtime).
CACHE_MAX = int(os.environ.get("TTS_CACHE_MAX_MB", "5120")) * 1024 * 1024
_new_since_prune = 0


def prune_cache() -> None:
    files = []
    total = 0
    with os.scandir(DATA) as it:
        for e in it:
            if e.name.endswith((".mp3", ".wav")) and e.is_file():
                st = e.stat()
                files.append((st.st_mtime, st.st_size, e.path))
                total += st.st_size
    if total <= CACHE_MAX:
        return
    before = total
    removed = 0
    for _, size, path in sorted(files):  # cũ nhất trước
        try:
            os.remove(path)
        except OSError:
            continue
        total -= size
        removed += 1
        if total <= CACHE_MAX * 0.9:
            break
    print(f"tts prune: xoá {removed} file ({(before - total) / 1048576:.1f}MB), "
          f"tổng {before / 1073741824:.2f}GB -> {total / 1073741824:.2f}GB "
          f"(giới hạn {CACHE_MAX / 1073741824:.1f}GB)", flush=True)


def _note_new() -> None:
    """Đếm file cache mới; mỗi 50 file quét prune 1 lần."""
    global _new_since_prune
    _new_since_prune += 1
    if _new_since_prune >= 50:
        _new_since_prune = 0
        prune_cache()

# Giọng Neural mặc định cho 3 ngôn ngữ (edge hỏng thì sang Google Translate TTS).
VOICES = {
    "en": "en-US-AriaNeural",
    "vi": "vi-VN-HoaiMyNeural",
    "zh": "zh-CN-XiaoxiaoNeural",
}

app = FastAPI()
# Web client gọi trực tiếp (browser/Tauri): cho phép mọi origin (LAN).
app.add_middleware(
    CORSMiddleware, allow_origins=["*"], allow_methods=["*"], allow_headers=["*"]
)


def detect_lang(text: str) -> str:
    """Nhận EN/VI/ZH theo ký tự (không gọi LibreTranslate: nó treo là mỗi đoạn chờ timeout,
    và kết quả phải ổn định vì quyết định tên file cache)."""
    if re.search(r"[\u4e00-\u9fff]", text):
        return "zh"
    if re.search(
        r"[àáạảãâầấậẩẫăằắặẳẵèéẹẻẽêềếệểễìíịỉĩòóọỏõôồốộổỗơờớợởỡùúụủũưừứựửữỳýỵỷỹđ]",
        text,
        re.I,
    ):
        return "vi"
    return "en"


def strip_md(t: str) -> str:
    """Bỏ cú pháp md, giữ chữ để đọc. Code/math do frontend loại trước khi gọi."""
    t = re.sub(r"```.*?```", " ", t, flags=re.S)  # code fence sót lại
    t = re.sub(r"`([^`]*)`", r"\1", t)
    t = re.sub(r"!\[\[[^\]]*\]\]", " ", t)  # embed wikilink (ảnh/file) -> bỏ
    t = re.sub(r"\[\[([^\]|]*\|)?([^\]|]*)\]\]", r"\2", t)  # [[a|b]] -> b
    t = re.sub(r"!\[([^\]]*)\]\([^)]*\)", r"\1", t)  # ảnh -> alt text
    t = re.sub(r"\[([^\]]*)\]\([^)]*\)", r"\1", t)  # link -> text
    t = re.sub(r"\$\$.*?\$\\$", " ", t, flags=re.S)  # math display sót lại
    t = re.sub(r"\$.+?\$", " ", t)  # math inline sót lại
    t = re.sub(r"[#>*_\-~]+", " ", t)
    return re.sub(r"\s+", " ", t).strip()

# ── Chia md thành đoạn đọc giống frontend (MarkdownView `blocks()` + `stripForSpeech`) ──
# Để TTS tự động (backend) tạo đúng mp3 mà trình duyệt sẽ xin khi bấm nghe/tải trước.
_FM = re.compile(r"^---\r?\n([\s\S]*?)\r?\n---\r?\n?")
_FENCE = re.compile(r"^ {0,3}(`{3,}|~{3,})")
_ATX = re.compile(r"^ {0,3}(#{1,6})(?=[ \t]|$)(.*)$")
_HR = re.compile(r"^ {0,3}(?:(?:\*[ \t]*){3,}|(?:-[ \t]*){3,}|(?:_[ \t]*){3,})$")
_QUOTE = re.compile(r"^ {0,3}>")
_LIST = re.compile(r"^( {0,3})([*+-]|\d{1,9}[.)])([ \t]+|$)")
_LIST_INT = re.compile(r"^ {0,3}(?:[*+-]|1[.)])[ \t]+\S")  # list chen ngang paragraph được
_HTML_TAGS = ("address|article|aside|base|basefont|blockquote|body|caption|center|col|colgroup|dd|details|dialog|dir|div|dl|dt"
              "|fieldset|figcaption|figure|footer|form|frame|frameset|h[1-6]|head|header|hr|html|iframe|legend|li|link|main"
              "|menu|menuitem|meta|nav|noframes|ol|optgroup|option|p|param|search|section|summary|table|tbody|td|tfoot|th"
              "|thead|title|tr|track|ul")
# html block loại 1-6 (chen ngang paragraph được) và loại 7 (thẻ đứng riêng 1 dòng, không chen paragraph)
_HTML = re.compile(r"^ {0,3}(?:<(?:script|pre|style|textarea)(?:[\s>]|$)|<!--|<\?|<![A-Za-z]|<!\[CDATA\[|</?(?:" + _HTML_TAGS + r")(?:[\s/>]|$))", re.I)
_HTML7 = re.compile(r"^ {0,3}(?:<[A-Za-z][\w-]*(?:\s+[A-Za-z_:][\w.:-]*(?:\s*=\s*(?:[^\s\"'=<>`]+|'[^']*'|\"[^\"]*\"))?)*\s*/?>|</[A-Za-z][\w-]*\s*>)\s*$")
_SETEXT = re.compile(r"^ {0,3}(=+|-+)[ \t]*$")
_TSEP = re.compile(r"^ {0,3}\|?[ \t]*:?-+:?[ \t]*(\|[ \t]*:?-+:?[ \t]*)*\|?[ \t]*$")
_MATH_ONLY = re.compile(r"^\s*\$[^$]+\$\s*$")
_IMG_ONLY = re.compile(r"^\s*(?:(?:!\[\[[^\]]+\]\]|!\[[^\]]*\]\([^)]*\))\s*)+$")
_CALLOUT = re.compile(r"^\s*>\s*\[!([\w-]+)\]([+-]?)[ \t]*(.*)$")


def _strip_md_fe(s: str) -> str:
    """stripMd của frontend (blockquote thường)."""
    s = re.sub(r"!\[\[[^\]]*\]\]", " ", s)
    s = re.sub(r"\[\[([^\]|#\]]+)(?:#[^\]|]*)?(?:\|([^\]]*))?\]\]", lambda m: m.group(2) if m.group(2) is not None else m.group(1), s)
    return re.sub(r"^[>\s#]*", "", s).strip()


def strip_for_speech(t: str) -> str:
    t = re.sub(r"\$\$[\s\S]*?\$\$", " ", t)
    t = re.sub(r"\$[^$\n]+\$", " ", t)
    t = re.sub(r"!\[\[[^\]]*\]\]", " ", t)
    t = re.sub(r"(^|\s)\^[A-Za-z0-9-]+\s*$", r"\1", t, flags=re.M)
    return re.sub(r"\[\[([^\]|#\]]*)(?:#[^\]|]*)?(?:\|([^\]]*))?\]\]", lambda m: m.group(2) if m.group(2) is not None else m.group(1), t)


def _table_at(lines: list[str], i: int) -> bool:
    return "|" in lines[i] and i + 1 < len(lines) and bool(_TSEP.match(lines[i + 1])) and "-" in lines[i + 1]


def _starts_block(lines: list[str], i: int) -> bool:
    l = lines[i]
    return bool(_FENCE.match(l) or _ATX.match(l) or _HR.match(l) or _QUOTE.match(l) or _HTML.match(l)
                or _LIST_INT.match(l) or l.lstrip().startswith("$$") or _table_at(lines, i))


def md_blocks(md: str) -> list[str]:
    """Text các block "speak" (chưa strip_for_speech), đúng thứ tự."""
    md = md.replace("\r\n", "\n").replace("\r", "\n")
    m = _FM.match(md)
    if m:
        md = md[m.end():]
    lines = md.split("\n")
    out: list[str] = []
    i, n = 0, len(lines)
    blank = lambda s: not s.strip()
    while i < n:
        l = lines[i]
        if blank(l):
            i += 1
            continue
        f = _FENCE.match(l)
        if f:
            ch, ln = f.group(1)[0], len(f.group(1))
            i += 1
            while i < n and not re.match(r"^ {0,3}" + re.escape(ch) + "{" + str(ln) + r",}[ \t]*$", lines[i]):
                i += 1
            i += 1
            continue
        if l.startswith("$$"):
            mm = re.match(r"^\$\$([\s\S]+?)\$\$[^\n]*(?:\n|$)", "\n".join(lines[i:]))
            if mm:
                i += mm.group(0).count("\n") + (0 if mm.group(0).endswith("\n") else 1)
                continue
        if l.startswith("    ") or l.startswith("\t"):
            while i < n and (blank(lines[i]) or lines[i].startswith("    ") or lines[i].startswith("\t")):
                i += 1
            continue
        h = _ATX.match(l)
        if h:
            txt = re.sub(r"(?:^|[ \t]+)#+[ \t]*$", "", h.group(2)).strip()
            if txt:
                out.append(txt)
            i += 1
            continue
        if _HR.match(l):
            i += 1
            continue
        if _QUOTE.match(l):
            raw = [l]
            i += 1
            while i < n and not blank(lines[i]) and (_QUOTE.match(lines[i]) or not _starts_block(lines, i)):
                raw.append(lines[i])
                i += 1
            c = _CALLOUT.match(raw[0])
            if c:
                typ = c.group(1).lower()
                title = c.group(3).strip() or typ[:1].upper() + typ[1:]
                body = "\n".join(re.sub(r"^\s*> ?", "", x) for x in raw[1:])
                out.append(f"{title}. {body}")
            else:
                out.append(_strip_md_fe("\n".join(raw)))
            continue
        lm = _LIST.match(l)
        if lm:
            i = _list_items(lines, i, out)
            continue
        if _table_at(lines, i):
            while i < n and not blank(lines[i]):
                i += 1
            continue
        if _HTML.match(l) or _HTML7.match(l):
            i = _html_end(lines, i)
            continue
        if re.match(r"^ {0,3}\[(?!\^)[^\]]+\]:[ \t]*\S", l):
            i += 1  # định nghĩa link [x]: url (không hiển thị)
            continue
        # paragraph (+ setext heading)
        para = [l]
        i += 1
        while i < n and not blank(lines[i]):
            if _SETEXT.match(lines[i]):
                i += 1
                break
            if _starts_block(lines, i):
                break
            para.append(lines[i])
            i += 1
        raw = "\n".join(para)
        if _MATH_ONLY.match(raw) or _IMG_ONLY.match(raw):
            continue
        out.append("\n".join(x.strip() for x in para).strip())
    return out


def _html_end(lines: list[str], i: int) -> int:
    """Dòng sau html block (CommonMark: loại 1-5 tới thẻ đóng, còn lại tới dòng trống)."""
    l, n = lines[i], len(lines)
    for start, end in ((r"<(?:script|pre|style|textarea)", r"</(?:script|pre|style|textarea)>"), (r"<!--", r"-->"),
                       (r"<\?", r"\?>"), (r"<!\[CDATA\[", r"\]\]>"), (r"<![A-Za-z]", r">")):
        if re.match(r"^ {0,3}" + start, l, re.I):
            while i < n and not re.search(end, lines[i], re.I):
                i += 1
            return i + 1
    while i < n and lines[i].strip():
        i += 1
    return i


def _list_items(lines: list[str], i: int, out: list[str]) -> int:
    """Mỗi item 1 block (text gồm cả dòng tiếp + list con, bỏ thụt lề). Trả về dòng sau list."""
    n = len(lines)
    blank = lambda s: not s.strip()
    while i < n:
        m = _LIST.match(lines[i])
        if not m:
            break
        ind = len(m.group(1)) + len(m.group(2)) + max(1, min(len(m.group(3).expandtabs(4)), 4) if m.group(3) else 1)
        first = lines[i][m.end():]
        body = [first]
        i += 1
        while i < n:
            l = lines[i]
            if blank(l):
                # dòng trống: item còn tiếp nếu dòng kế thụt đủ sâu
                j = i
                while j < n and blank(lines[j]):
                    j += 1
                if j < n and len(lines[j]) - len(lines[j].lstrip(" ")) >= ind:
                    body.extend([""] * (j - i))
                    i = j
                    continue
                break
            sp = len(l) - len(l.lstrip(" "))
            if sp >= ind:
                body.append(l[ind:])
            elif _LIST.match(l) or _FENCE.match(l) or _ATX.match(l) or _HR.match(l) or _QUOTE.match(l) or _HTML.match(l):
                # trong list, $$ và bảng không cắt item (marked coi là dòng nối tiếp)
                break
            else:
                body.append(l.strip())  # lazy continuation
            i += 1
        txt = "\n".join(body).strip("\n")
        txt = re.sub(r"^\[[ xX]\] +", "", txt)
        out.append(txt)
        # dòng trống giữa các item cùng list
        j = i
        while j < n and blank(lines[j]):
            j += 1
        if j < n and _LIST.match(lines[j]) and len(_LIST.match(lines[j]).group(1)) < ind:
            i = j
            continue
        break
    return i


def md_paragraphs(md: str) -> list[str]:
    """Đoạn sẽ gửi TTS (như frontend), bỏ đoạn rỗng sau khi strip."""
    res = []
    for b in md_blocks(md):
        t = strip_for_speech(b)
        if t.strip() and strip_md(t):
            res.append(t)
    return res


# Google Translate TTS (miễn phí, không key): dự phòng khi edge-tts bị throttle.
# Endpoint công khai của web translate.google.com, cần User-Agent trình duyệt.
GTTS_UA = (
    "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 "
    "(KHTML, like Gecko) Chrome/126.0 Safari/537.36"
)
GTTS_LANG = {"en": "en", "vi": "vi", "zh": "zh-CN"}


def _split_gtts(text: str, limit: int = 180) -> list[str]:
    """Chia text thành chunk ngắn tại ranh giới câu/từ (URL query giới hạn độ dài)."""
    parts = re.split(r"(?<=[.!?…。！？])\s+|\n+", text)
    chunks: list[str] = []
    cur = ""
    for p in parts:
        p = p.strip()
        if not p:
            continue
        if len(cur) + len(p) + 1 <= limit:
            cur = f"{cur} {p}".strip()
            continue
        if cur:
            chunks.append(cur)
        while len(p) > limit:  # câu quá dài: cắt cứng theo từ
            cut = p.rfind(" ", 0, limit)
            cut = cut if cut > 0 else limit
            chunks.append(p[:cut])
            p = p[cut:].strip()
        cur = p
    if cur:
        chunks.append(cur)
    return chunks or [text[:limit]]


def gtts_synthesize(text: str, lang: str) -> bytes:
    """Đọc bằng Google Translate, nối các chunk mp3 lại (cùng codec nên play liền mạch)."""
    tl = GTTS_LANG.get(lang, "en")
    out = bytearray()
    for ch in _split_gtts(text):
        req = urllib.request.Request(
            "https://translate.google.com/translate_tts?ie=UTF-8&client=tw-ob"
            + f"&tl={tl}&q={urllib.parse.quote(ch)}",
            headers={"User-Agent": GTTS_UA, "Referer": "https://translate.google.com/"},
        )
        with urllib.request.urlopen(req, timeout=20) as r:
            data = r.read()
        if not data:
            raise RuntimeError(f"google tts trả rỗng (lang={tl})")
        out.extend(data)
    if not out:
        raise RuntimeError("google tts không trả audio")
    return bytes(out)


def _vieneu_cues(text: str, limit: int = 300) -> list[str]:
    """Chia text thành cue ngắn tại ranh giới câu (adapter đọc theo từng cue)."""
    parts = re.split(r"(?<=[.!?…。！？])\s+|\n+", text)
    chunks: list[str] = []
    cur = ""
    for p in parts:
        p = p.strip()
        if not p:
            continue
        if len(cur) + len(p) + 1 <= limit:
            cur = f"{cur} {p}".strip()
            continue
        if cur:
            chunks.append(cur)
        while len(p) > limit:
            cut = p.rfind(" ", 0, limit)
            cut = cut if cut > 0 else limit
            chunks.append(p[:cut])
            p = p[cut:].strip()
        cur = p
    if cur:
        chunks.append(cur)
    return chunks or [text[:limit]]


def _vieneu_srt(text: str) -> bytes:
    """Text thường -> file SRT (timing giả, adapter đọc theo cue)."""
    out: list[str] = []
    t = 0
    for i, cue in enumerate(_vieneu_cues(text), 1):
        dur = max(3, min(15, len(cue) // 15))

        def ts(s: int) -> str:
            return f"{s // 3600:02d}:{(s // 60) % 60:02d}:{s % 60:02d},000"

        out += [str(i), f"{ts(t)} --> {ts(t + dur)}", cue, ""]
        t += dur + 1
    return ("\n".join(out) + "\n").encode("utf-8")


def _http(method: str, url: str, body: bytes | None = None, headers: dict | None = None, timeout: int = 60) -> tuple[int, bytes]:
    req = urllib.request.Request(url, data=body, headers=headers or {}, method=method)
    try:
        with urllib.request.urlopen(req, timeout=timeout) as r:
            return r.status, r.read()
    except urllib.error.HTTPError as e:
        return e.code, e.read()


def _wav_to_mp3(data: bytes) -> bytes:
    """wav PCM 16-bit của VienEU/ViFast -> mp3 64kbps (nhẹ ~10 lần, cùng định dạng cache với edge/google)."""
    import lameenc

    with wave.open(io.BytesIO(data)) as w:
        if w.getsampwidth() != 2:
            raise RuntimeError(f"wav {w.getsampwidth() * 8}-bit, cần 16-bit")
        enc = lameenc.Encoder()
        enc.set_bit_rate(64)
        enc.set_in_sample_rate(w.getframerate())
        enc.set_channels(w.getnchannels())
        enc.set_quality(2)
        pcm = w.readframes(w.getnframes())
    return enc.encode(pcm) + enc.flush()


def _vieneu3_wav(text: str, voice: str) -> bytes:
    """VienEU v3 Turbo lite trên GPU của PC (fs-nginx /vieneu3/, 16 ghế): mỗi câu 1 request, 16 câu song song, ghép lại."""
    from concurrent.futures import ThreadPoolExecutor

    def one(cue: str) -> bytes:
        st, raw = _http("POST", f"{VIENEU_URL}/vieneu3/v1/audio/speech",
                        json.dumps({"input": cue, "voice": voice, "response_format": "pcm"}).encode(),
                        {"Content-Type": "application/json"}, 600)
        if st != 200:
            raise RuntimeError(f"vieneu3 lỗi {st}: {raw[:200]!r}")
        return raw[: len(raw) // 2 * 2]

    with ThreadPoolExecutor(16) as ex:
        pcms = list(ex.map(one, _vieneu_cues(text)))
    gap = b"\0\0" * int(48000 * 0.2)
    buf = io.BytesIO()
    with wave.open(buf, "wb") as w:
        w.setnchannels(1)
        w.setsampwidth(2)
        w.setframerate(48000)
        w.writeframes(gap.join(pcms))
    return buf.getvalue()


def _vieneu_wav(text: str, voice: str) -> bytes:
    """VienEU: bản lite trên GPU của PC nếu chạy, không thì adapter Gradio (CPU mini): upload SRT -> call wrapper_2 -> đợi SSE
    -> tải wav."""
    import uuid as _uuid

    try:
        return _vieneu3_wav(text, voice)
    except Exception as e:  # noqa: BLE001 - PC tắt / thiếu giọng -> Gradio
        print(f"vieneu3 không dùng được, chuyển Gradio: {e}", flush=True)

    base = VIENEU_URL
    # 1. upload SRT
    bound = "----nk" + _uuid.uuid4().hex
    srt = _vieneu_srt(text)
    body = (
        f"--{bound}\r\nContent-Disposition: form-data; name=\"files\"; filename=\"nk.srt\"\r\n"
        f"Content-Type: application/x-subrip\r\n\r\n".encode() + srt + f"\r\n--{bound}--\r\n".encode()
    )
    st, raw = _http("POST", f"{base}/gradio_api/upload?upload_id={_uuid.uuid4().hex}", body,
                    {"Content-Type": f"multipart/form-data; boundary={bound}"}, 60)
    if st != 200:
        raise RuntimeError(f"vieneu upload srt lỗi {st}: {raw[:200]!r}")
    try:
        srv_path = json.loads(raw)[0]
    except Exception:
        raise RuntimeError(f"vieneu upload trả lạ: {raw[:200]!r}")
    # 2. gọi tổng hợp (tham số đúng thứ tự adapter wrapper_2)
    payload = {"data": [{"path": srv_path, "orig_name": "nk.srt", "meta": {"_type": "gradio.FileData"}},
                        voice, True, "wav", True, 32]}
    st, raw = _http("POST", f"{base}/gradio_api/call/wrapper_2", json.dumps(payload).encode(),
                    {"Content-Type": "application/json"}, 60)
    if st != 200:
        raise RuntimeError(f"vieneu call lỗi {st}: {raw[:200]!r}")
    try:
        event_id = json.loads(raw)["event_id"]
    except Exception:
        raise RuntimeError(f"vieneu call trả lạ: {raw[:200]!r}")
    # 3. đợi SSE tới event complete (phim dài vài phút: timeout rộng)
    req = urllib.request.Request(f"{base}/gradio_api/call/wrapper_2/{event_id}", method="GET")
    event, file_info = "", None
    try:
        with urllib.request.urlopen(req, timeout=900) as r:
            buf = b""
            while True:
                chunk = r.read(65536)
                if not chunk:
                    break
                buf += chunk
                while b"\n" in buf:
                    line, buf = buf.split(b"\n", 1)
                    line = line.strip().decode("utf-8", "replace")
                    if line.startswith("event:"):
                        event = line[6:].strip()
                    elif line.startswith("data:") and event == "complete":
                        try:
                            file_info = json.loads(line[5:].strip())[0]
                        except Exception:
                            pass
                        break
                if file_info:
                    break
    except Exception as e:
        raise RuntimeError(f"vieneu SSE lỗi: {e}")
    if not isinstance(file_info, dict) or not file_info.get("url"):
        raise RuntimeError("vieneu không trả file wav")
    url = file_info["url"]
    if url.startswith("/"):
        url = base + url
    # 4. tải wav (24kHz mono 16-bit)
    st, data = _http("GET", url, timeout=300)
    if st != 200 or len(data) < 1000:
        raise RuntimeError(f"vieneu tải wav lỗi {st} ({len(data)} bytes)")
    return data


class SynthBody(BaseModel):
    text: str
    voice: str = ""
    rate: str = ""
    # "vieneu" (= "auto") | "vifast" | "zerotts" | "edge": engine ưu tiên cho tiếng Việt; "google": ép google
    provider: str = "auto"
    # true: có mp3 của engine kia thì dùng luôn. Mặc định: chỉ khi provider "auto" (link công khai, không biết engine);
    # chọn engine cụ thể thì phát/tạo đúng engine đó, không dùng mp3 của engine cũ
    reuse: bool | None = None


def _engine(p: str) -> str:
    p = (p or "auto").lower()
    return p if p in ("edge", "google", "vifast", "zerotts") else "vieneu"


def vieneu_key(text: str) -> str:
    return hashlib.sha256(f"vieneu|{VIENEU_VOICE}|{text}".encode()).hexdigest()


def vifast_key(text: str) -> str:
    return hashlib.sha256(f"vifast|Ngọc Huyền|{text}".encode()).hexdigest()


def zerotts_key(text: str) -> str:
    return hashlib.sha256(f"zerotts|{ZEROTTS_VOICE}|{text}".encode()).hexdigest()


def edge_key(text: str, lang: str, voice: str = "", rate: str = "") -> str:
    return hashlib.sha256(f"{voice or VOICES[lang]}|{rate or DEFAULT_RATE}|{text}|".encode()).hexdigest()


def cache_key(text: str, lang: str, engine: str = "vieneu") -> str:
    """Tên file cache (không đuôi) của đoạn đã strip_md khi tạo bằng `engine`."""
    e = _engine(engine)
    if lang == "vi" and e == "vieneu":
        return vieneu_key(text)
    if lang == "vi" and e == "zerotts":
        return zerotts_key(text)
    return vifast_key(text) if lang == "vi" and e == "vifast" else edge_key(text, lang)


def _cached(key: str) -> bool:
    p = os.path.join(DATA, f"{key}.mp3")
    return os.path.exists(p) and os.path.getsize(p) > 0


class PlanBody(BaseModel):
    md: str
    engine: str = "vieneu"


@app.post("/plan")
def plan(b: PlanBody):
    """TTS tự động: md -> các đoạn frontend sẽ đọc + key cache của engine + đã có mp3 chưa."""
    out = []
    for t in md_paragraphs(b.md):
        s = strip_md(t)
        if len(s) > 5000:
            continue
        k = cache_key(s, detect_lang(s), b.engine)
        out.append({"text": t, "key": k, "done": _cached(k)})
    return {"paras": out}


class CachedBody(BaseModel):
    keys: list[str]


@app.post("/cached")
def cached(b: CachedBody):
    return {"done": [bool(re.fullmatch(r"[0-9a-f]{64}", k)) and _cached(k) for k in b.keys]}


@app.post("/forget")
def forget(b: CachedBody):
    """TTS tự động "tạo lại toàn bộ": xoá mp3 của các key."""
    n = 0
    for k in b.keys:
        p = os.path.join(DATA, f"{k}.mp3")
        if re.fullmatch(r"[0-9a-f]{64}", k) and os.path.exists(p):
            os.remove(p)
            n += 1
    return {"removed": n}


@app.get("/health")
def health():
    return {"status": "ok", "service": "nextkloud-tts"}


@app.get("/voices")
def voices():
    return VOICES


@app.get("/detect")
def detect(q: str):
    return {"language": detect_lang(q)}


def _save(out: str, data: bytes) -> None:
    with open(out + ".tmp", "wb") as f:
        f.write(data)
    os.replace(out + ".tmp", out)  # atomic, tránh file nửa vời
    _note_new()


async def _make_vieneu(text: str, key: str) -> None:
    # adapter chạy 1 job/lúc: khóa chung, request sau chờ request trước (rồi trúng cache nếu trùng)
    async with _vieneu_lock:
        if not _cached(key):
            wav = await asyncio.to_thread(_vieneu_wav, text, VIENEU_VOICE)
            _save(os.path.join(DATA, f"{key}.mp3"), await asyncio.to_thread(_wav_to_mp3, wav))


async def _vifast_call(path: str, body: dict, wav: bool = True) -> bytes:
    st, raw = await asyncio.to_thread(
        _http, "POST", f"{VIFAST_URL}{path}", json.dumps(body).encode(), {"Content-Type": "application/json"}, 600
    )
    if st != 200 or (wav and raw[:4] != b"RIFF"):
        raise RuntimeError(f"vifast{path} lỗi {st}: {raw[:200]!r}")
    return raw


async def _vieneu_part(text: str) -> bytes:
    async with _vieneu_lock:
        return await asyncio.to_thread(_vieneu_wav, text, VIENEU_VOICE)


async def _vifast_mixed(text: str) -> bytes | None:
    """Từ ViFast không đọc được (tiếng Anh lạ) -> VienEU cùng giọng Ngọc Huyền, ghép lại liền mạch. None = toàn tiếng Việt."""
    runs = json.loads(await _vifast_call("/split", {"text": text}, wav=False))["runs"]
    if not any(k == "en" for k, _ in runs):
        return None
    wavs = await asyncio.gather(*(_vieneu_part(t) if k == "en" else _vifast_call("/synthesize", {"text": t}) for k, t in runs))
    # kind "en": /join bỏ lần đọc lặp của VienEU với từ ngắn
    parts = [{"wav": base64.b64encode(w).decode(), "text": t, "kind": k} for w, (k, t) in zip(wavs, runs)]
    return await _vifast_call("/join", {"parts": parts})


async def _make_vifast(text: str, key: str) -> None:
    try:
        wav = await _vifast_mixed(text)
    except Exception:
        wav = None  # VienEU/split lỗi -> ViFast đọc cả đoạn như cũ
    wav = wav or await _vifast_call("/synthesize", {"text": text})
    _save(os.path.join(DATA, f"{key}.mp3"), await asyncio.to_thread(_wav_to_mp3, wav))


async def _make_zerotts(text: str, key: str) -> None:
    st, raw = await asyncio.to_thread(
        _http, "POST", f"{ZEROTTS_URL}/synthesize", json.dumps({"text": text, "voice": ZEROTTS_VOICE}).encode(),
        {"Content-Type": "application/json"}, 900,
    )
    if st != 200 or raw[:4] != b"RIFF":
        raise RuntimeError(f"zerotts lỗi {st}: {raw[:200]!r}")
    _save(os.path.join(DATA, f"{key}.mp3"), await asyncio.to_thread(_wav_to_mp3, raw))


async def _make_edge(text: str, lang: str, voice: str, rate: str, out: str, google_first: bool = False) -> None:
    """edge-tts lỗi thì sang Google Translate TTS ngay, và ngược lại; cả 2 hỏng thì thử lại 1 lượt sau 5s."""
    import edge_tts

    tmp = out + ".tmp"
    err: Exception = RuntimeError("no attempt made")
    order = ["google", "edge"] if google_first else ["edge", "google"]
    for w in (0, 5):
        if w:
            await asyncio.sleep(w)
        for eng in order:
            try:
                if eng == "edge":
                    await edge_tts.Communicate(text, voice, rate=rate).save(tmp)
                    if os.path.getsize(tmp) == 0:
                        raise RuntimeError(f"empty audio from {voice} (likely throttled)")
                    os.replace(tmp, out)
                    _note_new()
                else:
                    _save(out, await asyncio.to_thread(gtts_synthesize, text, lang))
                return
            except Exception as e:
                err = e
    if os.path.exists(tmp):
        os.remove(tmp)
    raise RuntimeError(f"edge+google: {err}")


def _serve(key: str) -> FileResponse:
    out = os.path.join(DATA, f"{key}.mp3")
    os.utime(out)  # vừa được nghe lại -> "mới dùng" cho LRU
    return FileResponse(out, media_type="audio/mpeg", filename=f"{key}.mp3")


@app.post("/synthesize")
async def synthesize(b: SynthBody):
    text = strip_md(b.text)
    if not text:
        raise HTTPException(400, "empty text after stripping")
    if len(text) > 5000:
        raise HTTPException(400, "text too long (max 5000 chars per paragraph)")
    os.makedirs(DATA, exist_ok=True)
    lang = detect_lang(text)
    voice = b.voice or VOICES[lang]
    rate = b.rate or DEFAULT_RATE
    eng = _engine(b.provider)
    if eng == "google":
        key = hashlib.sha256(f"{voice}|{rate}|{text}|google".encode()).hexdigest()
        if not _cached(key):
            try:
                await _make_edge(text, lang, voice, rate, os.path.join(DATA, f"{key}.mp3"), google_first=True)
            except Exception as e:
                raise HTTPException(502, f"tts failed: {e}")
        return _serve(key)
    ek = edge_key(text, lang, b.voice, b.rate)
    neural = lang == "vi" and not b.voice
    keys = {"vieneu": vieneu_key(text), "vifast": vifast_key(text), "zerotts": zerotts_key(text)} if neural else {}
    keys["edge"] = ek
    pref = eng if eng in keys else "edge"
    order = [pref] + [e for e in keys if e != pref]
    reuse = b.reuse if b.reuse is not None else (b.provider or "auto").lower() == "auto"
    for e in order if reuse else order[:1]:
        if _cached(keys[e]):
            return _serve(keys[e])
    # Tạo bằng engine ưu tiên; VienEU/ViFast/ZeroTTS lỗi -> rớt edge (vẫn có tiếng để nghe, TTS tự động sẽ thử lại sau).
    if pref != "edge":
        try:
            await {"vieneu": _make_vieneu, "vifast": _make_vifast, "zerotts": _make_zerotts}[pref](text, keys[pref])
            return _serve(keys[pref])
        except Exception:
            pass
    if not _cached(ek):
        try:
            await _make_edge(text, lang, voice, rate, os.path.join(DATA, f"{ek}.mp3"))
        except Exception as e:
            raise HTTPException(502, f"tts failed: {e}")
    return _serve(ek)
