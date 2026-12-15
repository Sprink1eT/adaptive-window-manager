// 提示窗宿主（#171）：按客户端创建并启动提示控制器，卸载时释放订阅。
// 控制器在 effect 里创建，React StrictMode 的二次挂载不会用到已释放的实例；
// 首次同步完成后才挂视图，视图第一次报告的可见性就是同步后的真实结果；
// 同步失败时视图不报告，窗口保持后端给的状态，等之后的推送再说。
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
  /** 时钟与定时器，测试注入受控时钟；默认真实时间。 */
  now?: () => number;
  setTimer?: (callback: () => void, delayMs: number) => () => void;
}

function exitMs(force: boolean | undefined): number {
  return force === true || prefersReducedMotion() ? 0 : tokens.motion.panelMs;
}

export function ToastHost({ client, onVisibilityChange, forceReducedMotion, now, setTimer }: ToastHostProps) {
  const [controller, setController] = useState<AutoFitToastController | null>(null);

  useEffect(() => {
    const created = new AutoFitToastController({
      client,
      now,
      setTimer,
      undoneHoldMs: tokens.motion.undoneHoldMs,
      fadeMs: () => exitMs(undefined),
    });
    let active = true;
    // 先完成首次同步（订阅 + 拉取）再挂视图：否则视图以“空”首帧向宿主报告不可见，
    // 真实提示窗会把后端刚以不激活方式显示的第一条提示立刻隐藏（PR #180 审查 1）。
    void created.start().finally(() => {
      if (active) {
        setController(created);
      }
    });
    return () => {
      active = false;
      setController(null);
      created.dispose();
    };
  }, [client, now, setTimer]);

  if (controller === null) {
    return null;
  }
  return (
    <ToastView
      controller={controller}
      exitMs={exitMs(forceReducedMotion)}
      onVisibilityChange={onVisibilityChange}
      setTimer={setTimer}
    />
  );
}
