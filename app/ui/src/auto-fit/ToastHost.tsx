// 提示窗宿主（#171）：按客户端创建并启动提示控制器，卸载时释放订阅。
// 控制器在 effect 里创建，React StrictMode 的二次挂载不会用到已释放的实例；
// 首次同步完成后才挂视图，视图第一次报告的可见性就是同步后的真实结果；
// 同步失败时视图不报告，窗口保持后端给的状态，等之后的推送再说。
// 提示面全部消失（isToastSurfaceEmpty，退场动画已结束）时，reportSurfaceEmpty 打开则通知后端隐藏提示窗。
// reportSurfaceHeight 打开且后端给了文档代次时，把卡片栈实际高度报给后端，让透明宿主收缩到卡片大小（#244）。
import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";

import type { AutoFitToastClient } from "../ipc/m3a-auto-fit-client";
import { prefersReducedMotion } from "../theme";
import { tokens } from "../../tokens";
import { AutoFitToastController } from "./toast-controller";
import { ToastHeightReporter } from "./toast-height-reporter";
import { ToastView } from "./ToastView";

export interface ToastHostProps {
  client: AutoFitToastClient;
  /** 内容可见性变化时通知宿主窗口（真实环境用来隐藏原生窗口），只报告不激活。 */
  onVisibilityChange?: (visible: boolean) => void;
  /** 提示面全部消失时调 report_toast_surface_empty 请后端隐藏提示窗（真实提示窗传 true）。 */
  reportSurfaceEmpty?: boolean;
  /** 报告卡片栈实际高度，请后端收缩宿主（真实提示窗传 true）；旧后端不带文档代次时自动不发。 */
  reportSurfaceHeight?: boolean;
  /** 高度报告的帧调度与测量，测试注入；默认 requestAnimationFrame 与计算样式。 */
  requestFrame?: (callback: () => void) => () => void;
  measureStack?: (stack: HTMLElement) => number | null;
  /** 演示页强制减少动画时传 true；默认跟随系统。 */
  forceReducedMotion?: boolean;
  /** 时钟与定时器，测试注入受控时钟；默认真实时间。 */
  now?: () => number;
  setTimer?: (callback: () => void, delayMs: number) => () => void;
}

function exitMs(force: boolean | undefined): number {
  return force === true || prefersReducedMotion() ? 0 : tokens.motion.panelMs;
}

export function ToastHost({
  client,
  onVisibilityChange,
  reportSurfaceEmpty = false,
  reportSurfaceHeight = false,
  requestFrame,
  measureStack,
  forceReducedMotion,
  now,
  setTimer,
}: ToastHostProps) {
  const [controller, setController] = useState<AutoFitToastController | null>(null);
  const [reporter, setReporter] = useState<ToastHeightReporter | null>(null);
  // 淡出开始时按最新偏好计时。切换偏好不应重建订阅或丢失“已撤销”。
  const reduced = useRef(forceReducedMotion);
  useLayoutEffect(() => {
    reduced.current = forceReducedMotion;
  }, [forceReducedMotion]);

  const handleVisibility = useCallback(
    (visible: boolean) => {
      onVisibilityChange?.(visible);
      if (!reportSurfaceEmpty) {
        return;
      }
      // 有内容时也要告诉控制器：在途空面报告回来后，只有宿主仍是空面（退场已结束）才补报。
      if (visible) {
        controller?.surfaceVisible();
      } else {
        controller?.reportSurfaceEmpty();
      }
    },
    [controller, onVisibilityChange, reportSurfaceEmpty],
  );

  useEffect(() => {
    const created = new AutoFitToastController({
      client,
      now,
      setTimer,
      undoneHoldMs: tokens.motion.undoneHoldMs,
      fadeMs: () => exitMs(reduced.current),
    });
    const createdReporter = createHeightReporter(created, client, reportSurfaceHeight, requestFrame);
    let active = true;
    // 先完成首次同步（订阅 + 拉取）再挂视图：否则视图以“空”首帧向宿主报告不可见，
    // 真实提示窗会把后端刚以不激活方式显示的第一条提示立刻隐藏（PR #180 审查 1）。
    void created.start().finally(() => {
      if (active) {
        setController(created);
        setReporter(createdReporter);
      }
    });
    return () => {
      active = false;
      setController(null);
      setReporter(null);
      createdReporter?.dispose();
      created.dispose();
    };
  }, [client, now, setTimer, reportSurfaceHeight, requestFrame]);

  const handleContentHeight = useCallback((height: number | null) => reporter?.setHeight(height), [reporter]);

  if (controller === null) {
    return null;
  }
  return (
    <ToastView
      controller={controller}
      exitMs={exitMs(forceReducedMotion)}
      onVisibilityChange={handleVisibility}
      setTimer={setTimer}
      onContentHeight={reporter === null ? undefined : handleContentHeight}
      measureStack={measureStack}
    />
  );
}

/** 只在宿主要求、客户端支持时建立高度报告；基线变化由控制器通知。 */
function createHeightReporter(
  controller: AutoFitToastController,
  client: AutoFitToastClient,
  enabled: boolean,
  requestFrame: ((callback: () => void) => () => void) | undefined,
): ToastHeightReporter | null {
  const report = client.reportToastSurfaceHeight?.bind(client);
  if (!enabled || report === undefined) {
    return null;
  }
  const reporter = new ToastHeightReporter({
    baseline: () => controller.heightBaseline(),
    report,
    repull: () => controller.repullForHeight(),
    requestFrame,
    onError: (operation) => {
      console.warn("撤销提示命令失败", operation);
    },
  });
  controller.onHeightBaseline(() => reporter.baselineChanged());
  return reporter;
}
