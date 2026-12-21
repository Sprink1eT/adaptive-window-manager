import { StrictMode, type ReactNode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./App";
import { ToastHost } from "./auto-fit/ToastHost";
import { CONTRACT_VERSION, MockIpcClient, createIpcClient } from "./ipc";
import {
  AUTO_FIT_TOAST_LABEL,
  TauriAutoFitMainClient,
  TauriAutoFitToastClient,
} from "./ipc/m3a-auto-fit-client";
import "virtual:awm-theme.css";
import "./styles.css";

const rootElement = document.getElementById("root");
if (!rootElement) {
  throw new Error("缺少根节点 #root");
}
const root = createRoot(rootElement);

function mount(node: ReactNode): void {
  root.render(<StrictMode>{node}</StrictMode>);
}

const client = createIpcClient();

if (client instanceof MockIpcClient) {
  // 纯浏览器开发（无 Tauri 运行时）：打开模拟数据演示页，演示代码单独分包。
  void import("./auto-fit/DemoPage").then(({ DemoPage }) => mount(<DemoPage />));
} else {
  void startInTauri();
}

async function startInTauri(): Promise<void> {
  const { getCurrentWindow } = await import("@tauri-apps/api/window");
  const current = getCurrentWindow();
  if (current.label === AUTO_FIT_TOAST_LABEL) {
    // 撤销提示窗：只用提示的 5 条命令。提示面全部消失（isToastSurfaceEmpty，退场动画结束）时
    // 由 report_toast_surface_empty 请后端以不激活方式隐藏本窗；前端不持有窗口隐藏权限，
    // 也从不调用 show / hide / setFocus，显示由后端负责（#170、#186）。
    // 卡片栈高度变化时报 report_toast_surface_height，由后端收缩宿主、卡外不挡点击（#244）；
    // 旧后端不给文档代次时不发，沿用原布局。
    document.body.dataset.view = "toast";
    mount(<ToastHost client={new TauriAutoFitToastClient()} reportSurfaceEmpty reportSurfaceHeight />);
    return;
  }
  const welcome = window.location.hash === "#welcome";
  mount(<App autoFit={new TauriAutoFitMainClient()} undo={client} settings={welcome ? client : undefined} />);
  // 启动握手（77 号契约）：版本不兼容只写控制台，失败不阻断渲染。
  client.handshake({ requestedContractVersion: CONTRACT_VERSION }).catch((error: unknown) => {
    console.error("IPC 契约握手失败", error);
  });
}
