-- TTS tự động: tạm dừng/tếp tục từng thư mục + chọn engine (vieneu/edge/auto=theo mặc định chung).
ALTER TABLE tts_watch ADD COLUMN IF NOT EXISTS paused BOOLEAN NOT NULL DEFAULT FALSE;
ALTER TABLE tts_watch ADD COLUMN IF NOT EXISTS engine TEXT NOT NULL DEFAULT 'auto';
-- Engine mặc định chung của user (áp cho thư mục để engine 'auto').
CREATE TABLE IF NOT EXISTS tts_default_engine(
    user_id UUID PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    engine TEXT NOT NULL DEFAULT 'vieneu'
);
