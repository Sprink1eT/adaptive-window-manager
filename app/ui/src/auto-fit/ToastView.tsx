// 撤销提示视图（#171，标签 auto-fit-toast 的窗口内容）。
// 只显示“已适配 · W × H”（无尺寸时只写“已适配”）与“撤销”；不显示应用名、图标、位置。
// 绝不调用 focus()、不请求激活窗口：不抢焦点由原生端以不激活方式显示窗口来保证，
// 这里也不给任何元素设 autoFocus。按钮仍是普通 <button>，用户自己 Tab 过来时可用键盘操作。
// 叠放（ADR 0011 第 3 节）：较早的提示在上、当前一轮在下；较早的普通提示只写“已有新的适配”，
// 无按钮、不响应悬停；较早的失败提示保留“打开适窗”。只有当前一轮的卡片带 role="status"。
import { useEffect, useLayoutEffect, useRef, useState, useSyncExternalStore } from "react";

import {
  isToastSurfaceEmpty,
  type AutoFitToastController,
  type RetainedView,
  type ToastView as ToastViewState,
} from "./toast-controller";
import { measureToastStack } from "./toast-height-measure";
import { FAILURE_TEXT, TOAST_TEXT, sizeReadout } from "./texts";

export interface ToastViewProps {
  controller: AutoFitToastController;
  /** 退场动画时长（毫秒），减少动画时为 0。 */
  exitMs: number;
  /** 内容可见性变化时通知宿主（真实窗口据此隐藏原生窗口）；只报告，不激活。 */
  onVisibilityChange?: (visible: boolean) => void;
  /** 退场定时器，测试注入受控时钟；默认 setTimeout。 */
  setTimer?: (callback: () => void, delayMs: number) => () => void;
  /** #244 卡片栈内容高度（逻辑像素）变化时回调；提示面空了报 null。 */
  onContentHeight?: (height: number | null) => void;
  /** 测量函数，测试注入；默认按计算样式量卡片。 */
  measureStack?: (stack: HTMLElement) => number | null;
}

function defaultTimer(callback: () => void, delayMs: number): () => void {
  const handle = setTimeout(callback, delayMs);
  return () => clearTimeout(handle);
}

/** 退场期间保留上一帧内容，让卡片淡出而不是瞬间消失。 */
function usePresence(
  view: ToastViewState,
  retained: readonly RetainedView[],
  exitMs: number,
  setTimer: (callback: () => void, delayMs: number) => () => void,
): { shown: ToastViewState; exiting: boolean } {
  const [lastVisible, setLastVisible] = useState(view.kind === "hidden" ? null : view);
  // 同轮转为保留卡时立即交给 RetainedCard，清掉上一帧以免保留卡先到期后旧帧重现。
  const exiting =
    view.kind === "hidden" &&
    exitMs > 0 &&
    lastVisible !== null &&
    !retained.some((item) => item.toastId === lastVisible.toastId);

  useEffect(() => {
    if (view.kind !== "hidden") {
      setLastVisible(view);
      return undefined;
    }
    if (!exiting) {
      setLastVisible(null);
      return undefined;
    }
    return setTimer(() => setLastVisible(null), exitMs);
  }, [view, exiting, exitMs, setTimer]);

  return { shown: exiting ? lastVisible : view, exiting };
}

/**
 * 每次渲染后量一次卡片栈；字体加载或换行等不经 React 的尺寸变化由 ResizeObserver 补上。
 * 只在数值变化时回调，空面回调 null。
 */
function useContentHeight(
  visible: boolean,
  onContentHeight: ((height: number | null) => void) | undefined,
  measureStack: (stack: HTMLElement) => number | null,
) {
  const stackRef = useRef<HTMLDivElement | null>(null);
  const last = useRef<number | null | undefined>(undefined);

  // 不带依赖：每次渲染后都量一次（卡片增减、失败说明出现、双卡压缩留白都会改变高度）。
  useLayoutEffect(() => {
    if (onContentHeight === undefined) {
      return undefined;
    }
    const stack = stackRef.current;
    const measure = () => {
      const height = visible && stack !== null ? measureStack(stack) : null;
      if (last.current !== height) {
        last.current = height;
        onContentHeight(height);
      }
    };
    measure();
    if (stack === null || typeof ResizeObserver !== "function") {
      return undefined;
    }
    const observer = new ResizeObserver(measure);
    for (const card of Array.from(stack.children)) {
      observer.observe(card);
    }
    return () => observer.disconnect();
  });

  return stackRef;
}

export function ToastView({
  controller,
  exitMs,
  onVisibilityChange,
  setTimer = defaultTimer,
  onContentHeight,
  measureStack = measureToastStack,
}: ToastViewProps) {
  const subscribe = (listener: () => void) => controller.subscribe(listener);
  const view = useSyncExternalStore(subscribe, () => controller.view());
  const synced = useSyncExternalStore(subscribe, () => controller.isSynced());
  const retained = useSyncExternalStore(subscribe, () => controller.retainedViews());
  const { shown, exiting } = usePresence(view, retained, exitMs, setTimer);
  // 退场动画期间 shown 仍是上一帧，动画结束且没有保留的旧提示才算全部消失。
  const visible = !isToastSurfaceEmpty(shown, retained);

  // 只在拿到后端权威结果后报告：订阅或首次拉取失败时的“空”不是真的没有提示，
  // 不能让宿主把后端以不激活方式显示的窗口藏掉（PR #180 第二轮复审 1）。
  const stackRef = useContentHeight(visible, onContentHeight, measureStack);

  const reported = useRef<boolean | null>(null);
  useEffect(() => {
    if (synced && onVisibilityChange !== undefined && reported.current !== visible) {
      reported.current = visible;
      onVisibilityChange(visible);
    }
  }, [synced, visible, onVisibilityChange]);

  if (!visible) {
    return null;
  }

  return (
    <div className="toast-stack" ref={stackRef}>
      {retained.map((item) => (
        <RetainedCard key={item.toastId} item={item} controller={controller} />
      ))}
      {shown.kind !== "hidden" && (
        <CurrentCard key={shown.toastId} shown={shown} exiting={exiting} controller={controller} />
      )}
    </div>
  );
}

function RetainedCard({ item, controller }: { item: RetainedView; controller: AutoFitToastController }) {
  if (item.kind === "superseded") {
    return (
      <section className="toast-card" data-phase="superseded" data-stacked="older">
        <p className="toast-message">{TOAST_TEXT.superseded}</p>
      </section>
    );
  }
  return (
    <section className="toast-card" data-phase="failed" data-stacked="older">
      <p className="toast-message toast-message--failure">{FAILURE_TEXT[item.category]}</p>
      <button
        type="button"
        className="button button--secondary"
        disabled={item.openPending}
        onClick={() => controller.clickOpenMainRetained(item.toastId)}
      >
        {TOAST_TEXT.openMain}
      </button>
      {item.sendFailed && <p className="toast-note">{TOAST_TEXT.openMainNotSent}</p>}
    </section>
  );
}

function CurrentCard({
  shown,
  exiting,
  controller,
}: {
  shown: Exclude<ToastViewState, { kind: "hidden" }>;
  exiting: boolean;
  controller: AutoFitToastController;
}) {
  const leaving = exiting || (shown.kind === "undone" && shown.leaving);
  return (
    <section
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
            disabled={exiting || shown.undoPending}
            onClick={() => controller.clickUndo()}
          >
            {TOAST_TEXT.undo}
          </button>
          {shown.sendFailed && <p className="toast-note">{TOAST_TEXT.undoNotSent}</p>}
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
          {shown.sendFailed && <p className="toast-note">{TOAST_TEXT.openMainNotSent}</p>}
        </>
      )}
    </section>
  );
}
