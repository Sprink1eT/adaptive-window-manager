// 撤销提示的悬停保活状态机：同一时刻只允许一条在途请求，响应回来后按最新意图补发。
import type { AutoFitToastClient } from "../ipc/m3a-auto-fit-client";
import type { AutoFitHoldAction, AutoFitToastSnapshot } from "../ipc/m3a-auto-fit-shapes";
import type { Target, ToastView } from "./toast-types";

export interface HoverContext {
  toast: AutoFitToastSnapshot | null;
  viewKind: ToastView["kind"];
  epoch: number;
  isCurrentEpoch: (epoch: number) => boolean;
  isDisposed: () => boolean;
  applyResponse: (incoming: AutoFitToastSnapshot | null, target: Target) => void;
  onError: (operation: string, error: unknown) => void;
}

export class ToastHoverTracker {
  /** 指针是否在卡片上。悬停意图由它与快照的 held 推出：在上且未保活 → hold；不在且已保活 → release。 */
  private pointerInside = false;
  /** 在途的悬停请求（同一时刻最多一条）。 */
  private inFlight: AutoFitHoldAction | null = null;
  /** 悬停请求连续被判 stale 的次数；到 2 次停止补发，等下一次指针事件，防止异常情况下空转。 */
  private staleCount = 0;

  constructor(private readonly client: AutoFitToastClient) {}

  pendingAction(): AutoFitHoldAction | null {
    return this.inFlight;
  }

  enter(): void {
    this.pointerInside = true;
    this.staleCount = 0;
  }

  leave(): void {
    this.pointerInside = false;
    this.staleCount = 0;
  }

  /** 忘掉指针位置与悬停意图（卡片消失或换轮时调用）。在途请求照常收尾，不再补发。 */
  reset(): void {
    this.pointerInside = false;
    this.staleCount = 0;
  }

  /** 会话隔离时丢弃在途标记，旧会话迟到响应由 epoch 校验丢弃。 */
  isolate(): void {
    this.inFlight = null;
    this.reset();
  }

  pump(getContext: () => HoverContext): void {
    const context = getContext();
    const { toast } = context;
    if (
      this.inFlight !== null ||
      toast === null ||
      toast.phase !== "shown" ||
      context.viewKind !== "shown" ||
      this.staleCount >= 2
    ) {
      return;
    }
    // 意图由指针位置与快照推出，而不是记住“上一次想做什么”：
    // 迟到的 held 响应若让已离开（或卡片已收起）的提示重新显示，这里会立即补一次 release，
    // 不会让它在没人看的情况下被保活到 60 秒（PR #180 审查补充）。
    let action: AutoFitHoldAction;
    if (this.pointerInside && !toast.held) {
      action = "hold";
    } else if (!this.pointerInside && toast.held) {
      action = "release";
    } else {
      return;
    }
    const target: Target = { toastId: toast.toastId, toastSeq: toast.toastSeq };
    const { epoch } = context;
    this.inFlight = action;
    this.client
      .setToastHold({
        sessionId: toast.sessionId,
        toastId: toast.toastId,
        undoToken: toast.undoToken,
        expectedRevision: toast.revision,
        action,
      })
      .then(
        (response) => {
          if (!context.isCurrentEpoch(epoch)) {
            return;
          }
          this.inFlight = null;
          if (context.isDisposed()) {
            return;
          }
          this.staleCount = response.result === "stale_state" ? this.staleCount + 1 : 0;
          context.applyResponse(response.toast, target);
          this.pump(getContext);
        },
        (error: unknown) => {
          if (!context.isCurrentEpoch(epoch)) {
            return;
          }
          this.inFlight = null;
          // 停止补发，等下一次指针事件再试；不打扰用户。
          this.staleCount = 2;
          context.onError("set_auto_fit_toast_hold", error);
        },
      );
  }
}
