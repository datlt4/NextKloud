// Link chia sẻ dạng /s/<token>[/...] (không dùng #): reverse proxy có cổng xác thực (Pangolin...) chuyển hướng
// về URL gốc sau khi nhập PIN và làm mất phần #fragment. Đổi sang route #/s/... mà app đang dùng.
const m = location.pathname.match(/^\/s\/(.+)$/);
if (m) history.replaceState(null, "", `/${location.search}#/s/${m[1]}`);
