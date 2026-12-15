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
import { installTheme } from "./theme";
import "./styles.css";

// 把令牌生成为 CSS 变量（浅色 / 深色 / 跟随系统），样式表只引用变量。
installTheme();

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
    // 撤销提示窗：只用提示的 4 条命令。内容隐藏时请原生窗口一起隐藏（hide 不会激活窗口）；
    // 再次显示由后端以不激活方式负责，前端从不调用 show / setFocus。
    document.body.dataset.view = "toast";
    // visible 为 false 即 isToastSurfaceEmpty 判定提示全部消失（含叠放里的旧提示）。
    // 契约给出提示窗专用的“内容已空”命令后，只把这里的 hide() 换成调用该命令。
    const hideWhenEmpty = (visible: boolean) => {
      if (!visible) {
        current.hide().catch(() => {
          console.warn("提示窗隐藏失败：原生端需给 auto-fit-toast 窗口隐藏权限");
        });
      }
    };
    mount(<ToastHost client={new TauriAutoFitToastClient()} onVisibilityChange={hideWhenEmpty} />);
    return;
  }
  mount(<App autoFit={new TauriAutoFitMainClient()} undo={client} />);
  // 启动握手（77 号契约）：版本不兼容只写控制台，失败不阻断渲染。
  client.handshake({ requestedContractVersion: CONTRACT_VERSION }).catch((error: unknown) => {
    console.error("IPC 契约握手失败", error);
  });
}
