"""ViFastTts (ONNX, CPU) giọng Ngọc Huyền: nạp model 1 lần, phục vụ HTTP cho nextkloud-tts.

POST /synthesize {"text": "..."} -> audio/wav (PCM 16-bit mono). Header X-Node = tên máy.
POST /split {"text": "..."} -> {"runs": [["vi"|"en", "..."], ...]}: tách từ ViFast không đọc được (tiếng Anh lạ).
POST /join {"parts": [{"wav": base64, "text": "...", "kind": "vi"|"en"}]} -> audio/wav: ghép wav các engine, nối liền mạch.
GET  /health -> {"status": "ok", "node": ...}
Chạy sau nginx (mini PC + Jetson Nano); WORKERS giới hạn số đoạn tổng hợp cùng lúc trên máy.
"""
import base64
import io
import json
import os
import re
import threading
import wave
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

import numpy as np
from vifasttts.frontend.chunking import chunk_text, pause_seconds
from vifasttts.frontend.normalizer import NormalizerOptions
from vifasttts.frontend.pipeline import parse_text
from vifasttts.types import ParseStatus
from vifasttts.runtime.onnx_engine import OnnxAcousticModel, OnnxVocoder
from vifasttts.runtime.postprocess import postprocess

MODELS = os.environ.get("MODELS", "/models")
NODE = os.environ.get("NODE_NAME", "vifast")
AC = OnnxAcousticModel(f"{MODELS}/acoustic.onnx", "cpu")
VO = OnnxVocoder(f"{MODELS}/vocoder.onnx", provider="cpu")
RATE = VO.sample_rate or int(AC.metadata.get("sample_rate", 24000))
V2 = AC.metadata.get("arch") == "v2_slot5"
SEM = threading.Semaphore(int(os.environ.get("WORKERS", "1")))
# dấu - _ . nối chữ với chữ/số (Thought-Action, get_weather, LLM-0727.pdf) -> tách thành từ riêng; số-số (3.5) giữ nguyên
_JOINER = re.compile(r"(?<=[^\W_])[-_.]+(?=[^\W\d_])|(?<=[^\W\d_])[-_.]+(?=\d)")


def prep(text: str) -> str:
    return _JOINER.sub(" ", text)


def synth(text: str) -> bytes:
    """Như iter_synthesize_onnx của repo (dialect north, speed 1) nhưng dùng session đã nạp sẵn."""
    opts = NormalizerOptions(dialect="north", exact_overrides={})
    chunks = chunk_text(prep(text), max_chars=400)
    out: list[np.ndarray] = []
    for i, c in enumerate(chunks):
        try:
            f = AC.features_from_text(c, dialect="north", options=opts)
        except ValueError:
            continue  # đoạn không có âm tiết đọc được (ký hiệu, code...)
        o = AC.run(f, speed=1.0) if V2 else AC.run(f)
        out.append(VO.waveform(np.asarray(o["mel"])))
        if i < len(chunks) - 1 and (n := int(RATE * pause_seconds(c))):
            out.append(np.zeros(n, dtype=np.float32))
    if not out:
        raise ValueError("không có âm tiết nào để tổng hợp")
    return _wav(postprocess(np.concatenate(out), RATE))


def split(text: str) -> list[list[str]]:
    """Gom các từ liền nhau cùng loại: "en" = ViFast cần fallback (đọc bằng VienEU), còn lại "vi"."""
    runs: list[list[str]] = []
    for it in parse_text(prep(text), resolve_oov=False):
        tok = ((it.raw or "") + (it.punctuation or "")).strip()
        if not tok:
            continue
        kind = "en" if it.status == ParseStatus.FALLBACK_REQUIRED else "vi"
        if runs and runs[-1][0] == kind:
            runs[-1][1] += " " + tok
        else:
            runs.append([kind, tok])
    return runs


def _read_wav(data: bytes) -> np.ndarray:
    """wav 16-bit bất kỳ -> float mono ở RATE."""
    from math import gcd

    from scipy.signal import resample_poly

    with wave.open(io.BytesIO(data)) as w:
        sr, ch = w.getframerate(), w.getnchannels()
        a = np.frombuffer(w.readframes(w.getnframes()), dtype="<i2").astype(np.float32) / 32768
    if ch > 1:
        a = a.reshape(-1, ch).mean(axis=1)
    if sr != RATE:
        g = gcd(sr, RATE)
        a = resample_poly(a, RATE // g, sr // g).astype(np.float32)
    return a


def _trim(a: np.ndarray, head: bool, tail: bool) -> np.ndarray:
    """Cắt khoảng lặng (< -40 dB) ở mép nối, chừa 15 ms."""
    idx = np.nonzero(np.abs(a) > 0.01)[0]
    if not idx.size:
        return a[:0]
    m = int(RATE * 0.015)
    return a[max(0, idx[0] - m) if head else 0:min(len(a), idx[-1] + m + 1) if tail else len(a)]


def _first_take(a: np.ndarray) -> np.ndarray:
    """VienEU hay đọc lặp từ ngắn ("Happy ... Happy"): cắt ở khoảng lặng ≥ 250 ms đầu tiên sau tiếng."""
    win = RATE // 100
    loud = np.abs(a[: len(a) // win * win]).reshape(-1, win).max(axis=1) > 0.01
    idx = np.nonzero(loud)[0]
    if idx.size < 2:
        return a
    gaps = np.nonzero(np.diff(idx) >= 25)[0]
    return a[: (idx[gaps[0]] + 1) * win] if gaps.size else a


def join(parts: list[dict]) -> bytes:
    """Mép nối: cắt lặng; đoạn trái kết thúc bằng dấu câu thì chèn nghỉ như ViFast, không thì crossfade 40 ms."""
    segs = []
    for p in parts:
        a, t = _read_wav(base64.b64decode(p["wav"])), str(p.get("text", ""))
        segs.append((_first_take(a) if p.get("kind") == "en" and len(t.split()) == 1 else a, t))
    segs = [(_trim(a, i > 0, i < len(segs) - 1), t) for i, (a, t) in enumerate(segs)]
    segs = [(a, t) for a, t in segs if a.size]
    if not segs:
        raise ValueError("không có audio để ghép")
    out, prev = segs[0]
    xf = int(RATE * 0.04)
    for a, t in segs[1:]:
        gap = pause_seconds(prev) if prev.rstrip()[-1:] in ".!?;:,…)" else 0.0
        if gap:
            out = np.concatenate([out, np.zeros(int(RATE * gap), dtype=np.float32), a])
        else:
            n = max(1, min(xf, len(out), len(a)))
            fo = np.linspace(1.0, 0.0, n, dtype=np.float32)
            out = np.concatenate([out[:-n], out[-n:] * fo + a[:n] * (1 - fo), a[n:]])
        prev = t
    return _wav(out)


def _wav(a: np.ndarray) -> bytes:
    pcm = (np.clip(a, -1.0, 1.0) * 32767.0).round().astype("<i2")
    buf = io.BytesIO()
    with wave.open(buf, "wb") as w:
        w.setnchannels(1)
        w.setsampwidth(2)
        w.setframerate(RATE)
        w.writeframes(pcm.tobytes())
    return buf.getvalue()


class H(BaseHTTPRequestHandler):
    def _send(self, code: int, body: bytes, ctype: str) -> None:
        self.send_response(code)
        self.send_header("Content-Type", ctype)
        self.send_header("Content-Length", str(len(body)))
        self.send_header("X-Node", NODE)
        self.end_headers()
        self.wfile.write(body)

    def _json(self, code: int, obj: dict) -> None:
        self._send(code, json.dumps(obj, ensure_ascii=False).encode(), "application/json; charset=utf-8")

    def do_GET(self) -> None:
        if self.path == "/health":
            self._json(200, {"status": "ok", "node": NODE, "sample_rate": RATE})
        else:
            self._json(404, {"error": "not found"})

    def do_POST(self) -> None:
        if self.path not in ("/synthesize", "/split", "/join"):
            return self._json(404, {"error": "not found"})
        n = int(self.headers.get("Content-Length", "0"))
        if not 0 < n <= (64 << 20 if self.path == "/join" else 256 * 1024):
            return self._json(400, {"error": "body rỗng hoặc quá lớn"})
        try:
            body = json.loads(self.rfile.read(n))
            if self.path == "/join":
                return self._send(200, join(body["parts"]), "audio/wav")
            text = str(body.get("text", "")).strip()
            if not text or len(text) > 6000:
                raise ValueError("text rỗng hoặc quá dài")
            if self.path == "/split":
                return self._json(200, {"runs": split(text)})
            with SEM:
                wav = synth(text)
        except (ValueError, TypeError, AttributeError, KeyError, json.JSONDecodeError) as e:
            return self._json(400, {"error": str(e)})
        except Exception as e:  # noqa: BLE001 - trả 500 thay vì sập
            return self._json(500, {"error": f"lỗi tổng hợp: {e}"})
        self._send(200, wav, "audio/wav")

    def log_message(self, *args) -> None:
        pass


class Server(ThreadingHTTPServer):
    daemon_threads = True

    def server_bind(self) -> None:
        import socketserver

        socketserver.TCPServer.server_bind(self)  # bỏ getfqdn (treo khi chặn DNS ngược)
        self.server_name, self.server_port = str(self.server_address[0]), int(self.server_address[1])


if __name__ == "__main__":
    synth("Xin chào.")  # khởi động nóng
    port = int(os.environ.get("PORT", "7862"))
    print(f"vifasttts {NODE} :{port} threads={os.environ.get('VIFASTT_INTRA_THREADS')} workers={SEM._value}", flush=True)
    Server(("0.0.0.0", port), H).serve_forever()
