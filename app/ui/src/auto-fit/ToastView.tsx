// 撤销提示视图（#171，标签 auto-fit-toast 的窗口内容）。
// 只显示“已适配 · W × H”（无尺寸时只写“已适配”）与“撤销”；不显示应用名、图标、位置。
// 绝不调用 focus()、不请求激活窗口：不抢焦点由原生端以不激活方式显示窗口来保证，
// 这里也不给任何元素设 autoFocus。按钮仍是普通 <button>，用户自己 Tab 过来时可用键盘操作。
import { useEffect, useRef, useState, useSyncExternalStore } from "react";

import type { AutoFitToastController, ToastView as ToastViewState } from "./toast-controller";
import { FAILURE_TEXT, TOAST_TEXT, sizeReadout } from "./texts";

export interface ToastViewProps {
  controller: AutoFitToastController;
  /** 退场动画时长（毫秒），减少动画时为 0。 */
  exitMs: number;
  /** 内容可见性变化时通知宿主（真实窗口据此隐藏原生窗口）；只报告，不激活。 */
  onVisibilityChange?: (visible: boolean) => void;
}

/** 退场期间保留上一帧内容，让卡片淡出而不是瞬间消失。 */
function usePresence(view: ToastViewState, exitMs: number): { shown: ToastViewState; exiting: boolean } {
  const [lastVisible, setLastVisible] = useState<ToastViewState | null>(view.kind === "hidden" ? null : view);
  const [exiting, setExiting] = useState(false);

  useEffect(() => {
    if (view.kind !== "hidden") {
      setLastVisible(view);
      setExiting(false);
      return undefined;
    }
    if (exitMs <= 0) {
      setLastVisible(null);
      setExiting(false);
      return undefined;
    }
    setExiting(true);
    const handle = setTimeout(() => {
      setLastVisible(null);
      setExiting(false);
    }, exitMs);
    return () => clearTimeout(handle);
  }, [view, exitMs]);

  if (view.kind !== "hidden") {
    return { shown: view, exiting: false };
  }
  return { shown: lastVisible ?? view, exiting };
}

export function ToastView({ controller, exitMs, onVisibilityChange }: ToastViewProps) {
  const view = useSyncExternalStore(
    (listener) => controller.subscribe(listener),
    () => controller.view(),
  );
  const { shown, exiting } = usePresence(view, exitMs);
  const visible = shown.kind !== "hidden";

  const reported = useRef<boolean | null>(null);
  useEffect(() => {
    if (onVisibilityChange !== undefined && reported.current !== visible) {
      reported.current = visible;
      onVisibilityChange(visible);
    }
  }, [visible, onVisibilityChange]);

  if (shown.kind === "hidden") {
    return null;
  }

  const leaving = exiting || (shown.kind === "undone" && shown.leaving);
  return (
    <section
      key={shown.toastId}
      className="toast-card"
      data-phase={shown.kind}
      data-leaving={leaving ? "true" : undefined}
      role="status"
      aria-live="polite"
      onPointerEnter={() => controller.pointerEnter()}
      onPointerLeave={() => controller.pointerLeave()}
    >
      {shown.kind === "shown" && (
        <>
          <p className="toast-message">
            <span>{TOAST_TEXT.fitted}</span>
            {shown.fittedSize !== null && (
              <>
                <span className="toast-separator" aria-hidden="true">
                  ·
                </span>
                <span className="readout readout--small">
                  {sizeReadout(shown.fittedSize.width, shown.fittedSize.height)}
                </span>
              </>
            )}
          </p>
          <button
            type="button"
            className="button button--primary"
            disabled={shown.undoPending}
            onClick={() => controller.clickUndo()}
          >
            {TOAST_TEXT.undo}
          </button>
        </>
      )}
      {shown.kind === "undone" && <p className="toast-message">{TOAST_TEXT.undone}</p>}
      {shown.kind === "failed" && (
        <>
          <p className="toast-message toast-message--failure">{FAILURE_TEXT[shown.category]}</p>
          <button
            type="button"
            className="button button--secondary"
            disabled={shown.openPending}
            onClick={() => controller.clickOpenMain()}
          >
            {TOAST_TEXT.openMain}
          </button>
        </>
      )}
    </section>
  );
}
