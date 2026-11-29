-- TTS tự động: thư mục user chọn để nền tạo sẵn mp3 cho mọi đoạn của file .md bên trong.
CREATE TABLE IF NOT EXISTS tts_watch (
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    path TEXT NOT NULL,
    created_at BIGINT NOT NULL,
    PRIMARY KEY (user_id, path)
);
