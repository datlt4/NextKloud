"""ViFastTts (ONNX, CPU) giọng Ngọc Huyền: nạp model 1 lần, phục vụ HTTP cho nextkloud-tts.

POST /synthesize {"text": "..."} -> audio/wav (PCM 16-bit mono). Header X-Node = tên máy.
GET  /health -> {"status": "ok", "node": ...}
Chạy sau nginx (mini PC + Jetson Nano); WORKERS giới hạn số đoạn tổng hợp cùng lúc trên máy.
"""
import io
import json
import os
import threading
import wave
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

import numpy as np
from vifasttts.frontend.chunking import chunk_text, pause_seconds
from vifasttts.frontend.normalizer import NormalizerOptions
from vifasttts.runtime.onnx_engine import OnnxAcousticModel, OnnxVocoder
from vifasttts.runtime.postprocess import postprocess

MODELS = os.environ.get("MODELS", "/models")
NODE = os.environ.get("NODE_NAME", "vifast")
AC = OnnxAcousticModel(f"{MODELS}/acoustic.onnx", "cpu")
VO = OnnxVocoder(f"{MODELS}/vocoder.onnx", provider="cpu")
RATE = VO.sample_rate or int(AC.metadata.get("sample_rate", 24000))
V2 = AC.metadata.get("arch") == "v2_slot5"
SEM = threading.Semaphore(int(os.environ.get("WORKERS", "1")))


def synth(text: str) -> bytes:
    """Như iter_synthesize_onnx của repo (dialect north, speed 1) nhưng dùng session đã nạp sẵn."""
    opts = NormalizerOptions(dialect="north", exact_overrides={})
    chunks = chunk_text(text, max_chars=400)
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
    pcm = (np.clip(postprocess(np.concatenate(out), RATE), -1.0, 1.0) * 32767.0).round().astype("<i2")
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
        if self.path != "/synthesize":
            return self._json(404, {"error": "not found"})
        n = int(self.headers.get("Content-Length", "0"))
        if not 0 < n <= 256 * 1024:
            return self._json(400, {"error": "body rỗng hoặc quá lớn"})
        try:
            text = str(json.loads(self.rfile.read(n)).get("text", "")).strip()
            if not text or len(text) > 6000:
                raise ValueError("text rỗng hoặc quá dài")
            with SEM:
                wav = synth(text)
        except (ValueError, TypeError, AttributeError, json.JSONDecodeError) as e:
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
