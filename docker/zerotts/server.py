"""ZeroTTS (zeroweight-ai/ZeroTTS, MIT) giọng Mai Chi trên GPU của PC: nạp model 1 lần, phục vụ HTTP cho nextkloud-tts / Kellyfin.

POST /synthesize {"text": "...", "voice"?: "maichi"} -> audio/wav (PCM 16-bit mono 48 kHz)
GET  /health -> {"status": "ok", "voices": [...], "provider": ..., "vram_limit_mb": ...}

VRAM: model nuôi KV cache theo từng frame và codec giải mã cả câu 1 lượt -> VRAM phình (tới ~6 GB) khi đoạn dài, nhất là
khi model không chịu dừng (text vụn như "(\nx\n,\ny\n)" -> sinh tới 1500 frame = 120 s). Nên: dọn khoảng trắng/dấu câu
vụn, cắt text thành đoạn ~ZT_CHUNK_SEC giây (chunking của zerotts), mỗi đoạn tối đa ~2x số frame ước theo độ dài chữ,
đọc lần lượt 1 đoạn/lúc; arena CUDA chỉ xin đúng phần cần (kSameAsRequested) và bị chặn ở ZT_GPU_MEM_MB. Codec (giải
mã cả đoạn audio 48 kHz 1 lượt, phần ăn VRAM nhất khi đọc) chạy CPU (ZT_CODEC_GPU=1 để đưa lên GPU). Đoạn nào vẫn hết
VRAM thì chia đôi đọc lại. KV cache giữ trên GPU giữa các frame (kvgpu.py, IO binding) thay vì chép qua numpy mỗi frame.
"""
import io
import json
import os
import re
import threading
import time
import wave
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

import numpy as np
import onnxruntime as ort
import kvgpu
import zerotts.synthesizer as _zs
from zerotts import ZeroTTS, normalize_vi_text
from zerotts.audio import concat_with_silence
from zerotts.chunking import _pack_pieces, _split_by_words, clean_segment_punctuation, normalize_punctuation, split_sentences

VOICE = os.environ.get("ZT_VOICE", "maichi")
CHUNK_SEC = float(os.environ.get("ZT_CHUNK_SEC", "8"))
GAP_SEC = float(os.environ.get("ZT_GAP_SEC", "0.15"))
GPU_MEM_MB = int(os.environ.get("ZT_GPU_MEM_MB", "2048"))
PORT = int(os.environ.get("PORT", "7864"))

CUDA = ("CUDAExecutionProvider", {
    "device_id": 0,
    "arena_extend_strategy": "kSameAsRequested",  # mặc định nhân đôi arena mỗi lần thiếu
    "gpu_mem_limit": GPU_MEM_MB << 20,
    "cudnn_conv_algo_search": "HEURISTIC",  # EXHAUSTIVE thử thuật toán tốn workspace lớn
})
PROVIDERS = [CUDA, "CPUExecutionProvider"] if "CUDAExecutionProvider" in ort.get_available_providers() else ["CPUExecutionProvider"]
if PROVIDERS[0] is CUDA:
    kvgpu.patch()
if os.environ.get("ZT_CODEC_GPU") != "1":
    _Codec = _zs.MossCodecDecoder
    _zs.MossCodecDecoder = lambda d, providers=None, **kw: _Codec(d, providers=["CPUExecutionProvider"], **kw)
TTS = ZeroTTS.from_pretrained(os.environ.get("ZT_MODEL", "zeroweight-ai/ZeroTTS"), providers=PROVIDERS,
                              intra_op_num_threads=int(os.environ.get("ZT_THREADS", "4")))
USED = TTS.prefix_step_sess.get_providers()[0]
LOCK = threading.Lock()  # 1 đoạn/lúc trên GPU


def tidy(text: str) -> str:
    """Xuống dòng/khoảng trắng gộp lại; chuỗi dấu câu vụn (", . ," của công thức bị bẻ dòng) còn 1 dấu."""
    text = re.sub(r"\s+", " ", text)
    text = re.sub(r"\s+([,.;:!?])", r"\1", text)
    return re.sub(r"([,.;:])(?:\s*[,.;:])+", r"\1", text).strip()


def max_frames(seg: str) -> int:
    """~15 ký tự/giây, 12.5 frame/giây: gấp 2 cộng 3 s đệm. Model không dừng thì cắt ở đây thay vì 1500 frame."""
    return int(40 + 2 * len(seg) / 15 * TTS.frame_rate)


def say(seg: str, voice: str, depth: int = 0) -> list:
    """Một đoạn; hết VRAM thì chia đôi theo khoảng trắng gần giữa và đọc từng nửa (tối đa 2 lần chia)."""
    try:
        with LOCK:
            return [TTS.synthesize(seg, voice=voice, max_frames=max_frames(seg))]
    except Exception as e:  # noqa: BLE001
        cut = seg.rfind(" ", 0, len(seg) // 2 + 1)
        if "Failed to allocate memory" not in str(e) or depth >= 2 or cut <= 0:
            raise
        print(f"hết VRAM ở đoạn {len(seg)} ký tự, chia đôi", flush=True)
        return say(seg[:cut], voice, depth + 1) + say(seg[cut + 1:], voice, depth + 1)


def chunk_vi(text: str, max_chars: int) -> list:
    """Cắt theo dấu câu, mỗi đoạn <= max_chars: hết câu > , ; : — ( ) “ ” > ranh giới từ. Gộp các cụm ngắn liền nhau."""
    units = []
    text = re.sub(r'"([^"]*)"', r"“\1”", text)  # "..." -> “...” (mở/đóng rõ ràng; trong đoạn sẽ thành nhịp nghỉ như dấu phẩy)
    for sent in split_sentences(text):
        if len(sent) <= max_chars:
            units.append(sent)
            continue
        atoms = []
        for p in (p for p in re.split(r"(?<=[,;:—–)”])\s+|\s+(?=[(“])", sent) if p.strip()):
            atoms += [p] if len(p) <= max_chars else _split_by_words(p, max_chars)
        units += _pack_pieces(atoms, max_chars)
    return _pack_pieces(units, max_chars)


def finish(seg: str, last: bool) -> str:
    """Chuẩn hoá dấu như zerotts, nhưng đoạn bị cắt giữa câu (không phải đoạn cuối) kết bằng dấu phẩy, không hạ giọng như hết câu."""
    out = clean_segment_punctuation(seg)
    return out[:-1] + "," if out and not last and seg.rstrip()[-1:] not in ".!?…" else out


def synth(text: str, voice: str) -> bytes:
    cs = chunk_vi(normalize_punctuation(normalize_vi_text(tidy(text))), int(CHUNK_SEC * 15))
    segs = [finish(s, i == len(cs) - 1) for i, s in enumerate(cs)]
    parts = []
    for s in (s for s in segs if re.search(r"\w", s)):
        parts += say(s, voice)
    audio = concat_with_silence(parts, GAP_SEC, TTS.sample_rate).reshape(-1)
    pcm = (np.clip(audio, -1, 1) * 32767).astype(np.int16).tobytes()
    buf = io.BytesIO()
    with wave.open(buf, "wb") as w:
        w.setnchannels(1)
        w.setsampwidth(2)
        w.setframerate(TTS.sample_rate)
        w.writeframes(pcm)
    return buf.getvalue()


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def _send(self, code: int, body: bytes, ctype: str, extra: dict | None = None) -> None:
        self.send_response(code)
        self.send_header("Content-Type", ctype)
        self.send_header("Content-Length", str(len(body)))
        for k, v in (extra or {}).items():
            self.send_header(k, v)
        self.end_headers()
        self.wfile.write(body)

    def _json(self, code: int, obj: dict) -> None:
        self._send(code, json.dumps(obj, ensure_ascii=False).encode(), "application/json; charset=utf-8")

    def do_GET(self) -> None:
        if self.path == "/health":
            self._json(200, {"status": "ok", "voices": TTS.list_voices(), "default": VOICE, "provider": USED,
                             "sample_rate": TTS.sample_rate, "vram_limit_mb": GPU_MEM_MB})
        else:
            self._json(404, {"error": "not found"})

    def do_POST(self) -> None:
        if self.path != "/synthesize":
            return self._json(404, {"error": "not found"})
        n = int(self.headers.get("Content-Length", "0"))
        if not 0 < n <= 256 * 1024:
            return self._json(400, {"error": "body rỗng hoặc quá lớn"})
        try:
            body = json.loads(self.rfile.read(n))
            text = str(body.get("text", "")).strip()
            if not text or len(text) > 6000:
                raise ValueError("text rỗng hoặc quá dài (tối đa 6000 ký tự)")
            t0 = time.time()
            wav = synth(text, str(body.get("voice") or VOICE))
        except (ValueError, TypeError, AttributeError, KeyError, json.JSONDecodeError) as e:
            return self._json(400, {"error": str(e)})
        except Exception as e:  # noqa: BLE001 - trả 500 thay vì sập (vd hết VRAM)
            return self._json(500, {"error": f"lỗi tổng hợp: {e}"})
        self._send(200, wav, "audio/wav", {"X-Synth-Seconds": f"{time.time() - t0:.2f}"})

    def log_message(self, *args) -> None:
        pass


class Server(ThreadingHTTPServer):
    daemon_threads = True

    def server_bind(self) -> None:
        import socketserver

        socketserver.TCPServer.server_bind(self)  # bỏ getfqdn (treo khi chặn DNS ngược)
        self.server_name, self.server_port = str(self.server_address[0]), int(self.server_address[1])


if __name__ == "__main__":
    print(f"zerotts :{PORT} provider={USED} codec={TTS.codec._decode_full_sess.get_providers()[0]} voice={VOICE} "
          f"vram_limit={GPU_MEM_MB}MB chunk={CHUNK_SEC}s", flush=True)
    Server(("0.0.0.0", PORT), Handler).serve_forever()
