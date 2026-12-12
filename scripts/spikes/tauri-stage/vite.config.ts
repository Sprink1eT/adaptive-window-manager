import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import { resolve } from "node:path";

// 两个入口：index.html = 舞台层（纯 Canvas2D，不带 React，保持轻），settings.html = 设置窗口（React）
export default defineConfig({
  plugins: [react()],
  build: {
    target: "chrome120",
    rollupOptions: {
      input: { index: resolve(__dirname, "index.html"), settings: resolve(__dirname, "settings.html"), dock: resolve(__dirname, "dock.html") },
    },
  },
});
