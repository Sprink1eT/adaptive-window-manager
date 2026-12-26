import { defineConfig } from "vitest/config";
import react from "@vitejs/plugin-react";
import { previewComfort } from "./scripts/preview-comfort.mjs";
import { tokens } from "./ui/tokens.ts";
import { themeCss } from "./ui/src/theme.ts";

// 让 Vite 将令牌与应用样式一同打包。正式版的 CSP 不接受运行期插入的内联样式。
const themeId = "virtual:awm-theme.css";
const themeStyles = {
  name: "awm-theme",
  resolveId(id) {
    if (id === themeId) return "\0" + themeId;
  },
  load(id) {
    if (id === "\0" + themeId) return themeCss(tokens);
  },
};

// 前端源码统一放 ui/，构建产物交给 Tauri 作为 frontendDist（../ui/dist）。
export default defineConfig({
  root: "ui",
  plugins: [react(), themeStyles, previewComfort],
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
  },
  build: {
    outDir: "dist",
    emptyOutDir: true,
  },
  test: {
    environment: "jsdom",
    include: ["src/**/*.test.{ts,tsx}"],
  },
});
