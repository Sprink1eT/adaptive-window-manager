// 提示窗宿主（#171）：按客户端创建并启动提示控制器，卸载时释放订阅。
// 控制器在 effect 里创建，React StrictMode 的二次挂载不会用到已释放的实例。
import { useEffect, useState } from "react";

import type { AutoFitToastClient } from "../ipc/m3a-auto-fit-client";
import { prefersReducedMotion } from "../theme";
import { tokens } from "../../tokens";
import { AutoFitToastController } from "./toast-controller";
import { ToastView } from "./ToastView";

export interface ToastHostProps {
  client: AutoFitToastClient;
  /** 内容可见性变化时通知宿主窗口（真实环境用来隐藏原生窗口），只报告不激活。 */
  onVisibilityChange?: (visible: boolean) => void;
  /** 演示页强制减少动画时传 true；默认跟随系统。 */
  forceReducedMotion?: boolean;
}

function exitMs(force: boolean | undefined): number {
  return force === true || prefersReducedMotion() ? 0 : tokens.motion.panelMs;
}

export function ToastHost({ client, onVisibilityChange, forceReducedMotion }: ToastHostProps) {
  const [controller, setController] = useState<AutoFitToastController | null>(null);

  useEffect(() => {
    const created = new AutoFitToastController({
      client,
      undoneHoldMs: tokens.motion.undoneHoldMs,
      fadeMs: () => exitMs(undefined),
    });
    setController(created);
    void created.start();
    return () => {
      created.dispose();
    };
  }, [client]);

  if (controller === null) {
    return null;
  }
  return (
    <ToastView
      controller={controller}
      exitMs={exitMs(forceReducedMotion)}
      onVisibilityChange={onVisibilityChange}
    />
  );
}
