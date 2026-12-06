"""KV cache (packed_kv, cross_kv) stays on the GPU between frames via IO binding instead of numpy round trips."""
import numpy as np
import onnxruntime as ort
import zerotts.synthesizer as zs


def _run(sess, feeds, on_gpu):
    io = sess.io_binding()
    keep = []
    for k, v in feeds.items():
        if isinstance(v, ort.OrtValue):
            io.bind_ortvalue_input(k, v)
        else:
            v = np.ascontiguousarray(v); keep.append(v)
            io.bind_cpu_input(k, v)
    for o in sess.get_outputs():
        io.bind_output(o.name, "cuda" if o.name in on_gpu else "cpu")
    sess.run_with_iobinding(io)
    return [v if o.name in on_gpu else v.numpy() for o, v in zip(sess.get_outputs(), io.get_outputs())]


def _init(self, text_ids, txt_lengths, voice_emb):
    B, V, L = voice_emb.shape[0], voice_emb.shape[1], text_ids.shape[1]
    if text_ids.shape[0] != B:
        text_ids = np.broadcast_to(text_ids, (B, L)); txt_lengths = np.broadcast_to(txt_lengths, (B,))
    _, text_valid, soa, cross_kv = _run(self.text_encoder_sess, {"text_ids": text_ids, "txt_lengths": txt_lengths}, {"cross_kv"})
    ext = np.concatenate([voice_emb.astype(np.float32), soa.astype(np.float32)], axis=1)
    T = V + 1
    hidden, kv, valid = _run(self.prefix_step_sess, {
        "external_embed": ext, "use_external_embed": np.ones((B, T), dtype=bool),
        "frame_codes": np.zeros((B, T, self.num_codebooks), dtype=np.int64),
        "new_pos": np.tile(np.arange(T, dtype=np.int64), (B, 1)), "new_valid": np.ones((B, T), dtype=bool),
        "packed_kv": np.zeros((self.n_layers, 2, B, self.n_heads, 0, self.d_head), dtype=np.float32),
        "new_bidirectional": np.concatenate([np.ones((B, V), dtype=bool), np.zeros((B, 1), dtype=bool)], axis=1),
        "past_valid": np.zeros((B, 0), dtype=bool), "cross_kv": cross_kv, "text_valid": text_valid,
    }, {"new_packed_kv"})
    return hidden[:, -1, :], kv, valid, cross_kv, text_valid


def _frame(self, frame_codes, frame_index, packed_kv, full_valid, n_voice=0, cross_kv=None, text_valid=None):
    B = full_valid.shape[0]
    if frame_codes.shape[0] != B:
        frame_codes = np.broadcast_to(frame_codes, (B,) + frame_codes.shape[1:])
    pos = np.tile((n_voice + 1 + frame_index).astype(np.int64).reshape(1, 1), (B, 1))
    hidden, kv, valid = _run(self.prefix_step_sess, {
        "external_embed": np.zeros((B, 1, self.d_model), dtype=np.float32), "use_external_embed": np.zeros((B, 1), dtype=bool),
        "frame_codes": frame_codes, "new_pos": pos, "new_valid": np.ones((B, 1), dtype=bool),
        "packed_kv": packed_kv, "past_valid": full_valid, "cross_kv": cross_kv,
        "new_bidirectional": np.zeros((B, 1), dtype=bool), "text_valid": text_valid,
    }, {"new_packed_kv"})
    return hidden[:, -1, :], kv, valid


def patch():
    zs.ZeroTTS._prefix_step_init = _init
    zs.ZeroTTS._prefix_step_frame = _frame
