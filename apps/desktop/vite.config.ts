import { defineConfig } from "vite";
import solid from "vite-plugin-solid";
import { readFileSync } from "node:fs";

const version = JSON.parse(readFileSync("./package.json", "utf8")).version;

export default defineConfig({
  plugins: [solid()],
  define: { __APP_VERSION__: JSON.stringify(version) },
  clearScreen: false,
  server: { port: 1420, strictPort: true },
  build: {
    target: "es2020",
    // Giữ bundle nhẹ cho máy yếu (Samsung A8 Star): code-split theo route/viewer.
    chunkSizeWarningLimit: 600,
  },
});
