import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { invoke } from "@tauri-apps/api/core";
import { App } from "./App";
import "./tokens.css";
import "./app.css";

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <App />
  </StrictMode>,
);

// 首帧画完后通知 Rust 显示窗口（窗口建出来时是隐藏的，避免白闪）；M7 用这个时间戳
const t0 = (window as unknown as { __T0__: number }).__T0__;
requestAnimationFrame(() => {
  requestAnimationFrame(() => {
    void invoke("settings_ready", { t0, rafEpoch: performance.timeOrigin + performance.now() });
  });
});
