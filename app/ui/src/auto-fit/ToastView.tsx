// 撤销提示视图（#171，标签 auto-fit-toast 的窗口内容）。
// 只显示“已适配 · W × H”（无尺寸时只写“已适配”）与“撤销”；不显示应用名、图标、位置。
// 绝不调用 focus()、不请求激活窗口：不抢焦点由原生端以不激活方式显示窗口来保证，
// 这里也不给任何元素设 autoFocus。按钮仍是普通 <button>，用户自己 Tab 过来时可用键盘操作。
// 叠放（ADR 0011 第 3 节）：较早的提示在上、当前一轮在下；较早的普通提示只写“已有新的适配”，
// 较早的失败提示保留“打开适窗”。只有当前一轮的卡片带 role="status"。
// #214：悬停暂停倒计时，倒计时条冻结；每张卡（“已撤销”除外）有可聚焦的 ×，不做划动关闭。
// 较早的普通提示也响应悬停，只在本地暂停，不发命令。
import { useEffect, useLayoutEffect, useReducer, useRef, useState, useSyncExternalStore, type CSSProperties } from "react";

import {
  isToastSurfaceEmpty,
  type AutoFitToastController,
  type CountdownSource,
  type RetainedView,
  type ToastView as ToastViewState,
} from "./toast-controller";
import { measureToastStack } from "./toast-height-measure";
import { FAILURE_TEXT, TOAST_TEXT, sizeReadout } from "./texts";
import { toastCountdown } from "./toast-timeline";

export interface ToastViewProps {
  controller: AutoFitToastController;
  /** 退场动画时长（毫秒），减少动画时为 0。 */
  exitMs: number;
  /** 内容可见性变化时通知宿主（真实窗口据此隐藏原生窗口）；只报告，不激活。 */
  onVisibilityChange?: (visible: boolean) => void;
  /** 退场定时器，测试注入受控时钟；默认 setTimeout。 */
  setTimer?: (callback: () => void, delayMs: number) => () => void;
  /** 本地时钟，只用来画倒计时条；默认 Date.now。 */
  now?: () => number;
  /** #244 卡片栈内容高度（逻辑像素）变化时回调；提示面空了报 null。 */
  onContentHeight?: (height: number | null) => void;
  /** 测量函数，测试注入；默认按计算样式量卡片。 */
  measureStack?: (stack: HTMLElement) => number | null;
}

type Timer = (callback: () => void, delayMs: number) => () => void;

function defaultNow(): number {
  return Date.now();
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
  now = defaultNow,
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
        <RetainedCard key={item.toastId} item={item} controller={controller} now={now} setTimer={setTimer} />
      ))}
      {shown.kind !== "hidden" && (
        <CurrentCard
          key={shown.toastId}
          shown={shown}
          exiting={exiting}
          controller={controller}
          now={now}
          setTimer={setTimer}
        />
      )}
    </div>
  );
}

/** 每张卡的 ×（符号由样式画出）：普通按钮，点击或 Enter / Space 关闭；不请求焦点。 */
function CloseButton({ onClose, disabled = false }: { onClose: () => void; disabled?: boolean }) {
  return (
    <button type="button" className="toast-close" aria-label={TOAST_TEXT.close} disabled={disabled} onClick={onClose} />
  );
}

/**
 * 倒计时条（#214）：比例 = 剩余 / 签发寿命。走动时用 CSS 动画从当前比例线性缩到 0；
 * 暂停时静止，到恢复时刻重画一次接着走。没有 lifetimeMs 时不画。
 */
function CountdownBar({ source, now, setTimer }: { source: CountdownSource; now: () => number; setTimer: Timer }) {
  const [, redraw] = useReducer((count: number) => count + 1, 0);
  const at = now();
  const countdown = toastCountdown(source, at);
  const resumeAtMs = source.hold?.resumeAtMs ?? null;
  const waitMs = countdown.frozen && resumeAtMs !== null ? resumeAtMs - at : null;
  useEffect(() => (waitMs === null ? undefined : setTimer(redraw, Math.max(0, waitMs))), [waitMs, setTimer]);
  if (countdown.barFraction === null || countdown.remainingMs === null) {
    return null;
  }
  const segment = countdown.frozen ? `frozen:${resumeAtMs}:${countdown.remainingMs}` : "running";
  return (
    <div className="toast-countdown" aria-hidden="true" data-frozen={countdown.frozen ? "true" : undefined}>
      <CountdownFill
        key={`${source.expiresAtMs}:${source.lifetimeMs}:${segment}`}
        fraction={countdown.barFraction}
        initialRemainingMs={countdown.remainingMs}
        frozen={countdown.frozen}
      />
    </div>
  );
}

function CountdownFill({ fraction, initialRemainingMs, frozen }: {
  fraction: number;
  initialRemainingMs: number;
  frozen: boolean;
}) {
  // 同一段动画由 CSS 自己计时。保留起点，直到截止或暂停状态切换。
  const [segment] = useState(() => ({
    running: !frozen && initialRemainingMs > 0,
    style: {
      "--toast-countdown-from": fraction,
      "--toast-countdown-ms": `${initialRemainingMs}ms`,
    },
  }));
  const style = { ...segment.style, "--toast-countdown-current": fraction } as CSSProperties;
  return <span className="toast-countdown__fill" data-running={segment.running ? "true" : undefined} style={style} />;
}

function RetainedCard({
  item,
  controller,
  now,
  setTimer,
}: {
  item: RetainedView;
  controller: AutoFitToastController;
  now: () => number;
  setTimer: Timer;
}) {
  if (item.kind === "superseded") {
    return (
      <section
        className="toast-card"
        data-phase="superseded"
        data-stacked="older"
        onPointerEnter={() => controller.pointerEnterRetained(item.toastId)}
        onPointerLeave={() => controller.pointerLeaveRetained(item.toastId)}
      >
        <p className="toast-message">{TOAST_TEXT.superseded}</p>
        <CloseButton onClose={() => controller.dismissRetained(item.toastId)} />
        {item.countdown !== undefined && <CountdownBar source={item.countdown} now={now} setTimer={setTimer} />}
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
      <CloseButton onClose={() => controller.dismissRetained(item.toastId)} />
      {item.sendFailed && <p className="toast-note">{TOAST_TEXT.openMainNotSent}</p>}
    </section>
  );
}

function CurrentCard({
  shown,
  exiting,
  controller,
  now,
  setTimer,
}: {
  shown: Exclude<ToastViewState, { kind: "hidden" }>;
  exiting: boolean;
  controller: AutoFitToastController;
  now: () => number;
  setTimer: Timer;
}) {
  const leaving = exiting || (shown.kind === "undone" && shown.leaving);
  return (
    <section
      className="toast-card"
      data-phase={shown.kind}
      data-leaving={leaving ? "true" : undefined}
      role="status"
      aria-live="polite"
      onPointerEnter={() => controller.pointerEnter(shown.toastId)}
      onPointerLeave={() => controller.pointerLeave(shown.toastId)}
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
          <CloseButton disabled={exiting || shown.undoPending} onClose={() => controller.dismissCurrent()} />
          {shown.sendFailed && <p className="toast-note">{TOAST_TEXT.undoNotSent}</p>}
          {shown.countdown !== undefined && !exiting && (
            <CountdownBar source={shown.countdown} now={now} setTimer={setTimer} />
          )}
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
          <CloseButton disabled={exiting} onClose={() => controller.dismissCurrent()} />
          {shown.sendFailed && <p className="toast-note">{TOAST_TEXT.openMainNotSent}</p>}
        </>
      )}
    </section>
  );
}
