-- Hash nội dung file (server tự tính nền) để upload bỏ qua file đã có: NULL = chưa tính, '-' = không đọc được.
ALTER TABLE files ADD COLUMN IF NOT EXISTS sha256 TEXT;
CREATE INDEX IF NOT EXISTS files_by_sha256 ON files (user_id, sha256) WHERE sha256 IS NOT NULL;
CREATE INDEX IF NOT EXISTS files_sha256_todo ON files (modified DESC) WHERE sha256 IS NULL AND NOT is_dir;
