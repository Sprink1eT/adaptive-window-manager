import { StrictMode, type ReactNode } from "react";
import { createRoot } from "react-dom/client";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { setThemeMode } from "./theme";
import { readTrayTheme } from "./tray-theme";
import { App } from "./App";
import { ToastHost } from "./auto-fit/ToastHost";
import { CONTRACT_VERSION, MockIpcClient, TauriIpcClient, createIpcClient } from "./ipc";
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
  // 在等待握手和加载管理页之前恢复外观，其他入口不读这项偏好。
  const tray = current.label === "main" && window.location.hash === "#smart-tray" && client instanceof TauriIpcClient;
  if (tray) setThemeMode(readTrayTheme() ?? "system");
  // 主窗挂载就会订阅和读取业务状态，必须先通过 v1 握手。
  try {
    await client.handshake({ requestedContractVersion: CONTRACT_VERSION });
  } catch {
    mount(<p className="app-shell" role="alert">无法连接适窗后台，请重启适窗。</p>);
    return;
  }
  if (tray) {
    const { TrayStatus } = await import("./TrayStatus");
    mount(<TrayStatus client={client} />);
    return;
  }
  const welcome = window.location.hash === "#welcome";
  mount(<App autoFit={new TauriAutoFitMainClient()} undo={client} settings={welcome ? client : undefined} />);
}
