// 空面隐藏通知状态机：负责水位去重、在途保护与失败后自动停用（由后端超时兜底）。
import type { AutoFitToastClient } from "../ipc/m3a-auto-fit-client";
import type {
  AutoFitToastSnapshot,
  ReportToastSurfaceEmptyRequest,
  ReportToastSurfaceEmptyResponse,
} from "../ipc/m3a-auto-fit-shapes";
import type { ToastHighWater } from "../ipc/m3a-auto-fit-ordering";
import { sameMark, type SurfaceMark } from "./toast-types";

export interface SurfaceReportContext {
  disposed: boolean;
  synced: boolean;
  empty: boolean;
  high: ToastHighWater | null;
  epoch: number;
  isCurrentEpoch: (epoch: number) => boolean;
  isDisposed: () => boolean;
  reconcile: (mark: SurfaceMark) => void;
  updateRetained: (incoming: AutoFitToastSnapshot) => boolean;
  decideAccept: (incoming: AutoFitToastSnapshot) => boolean;
  accept: (incoming: AutoFitToastSnapshot) => void;
  render: () => void;
  onError: (operation: string, error: unknown) => void;
}

export class SurfaceEmptyReporter {
  /** 空面隐藏通知是否可用：任一次调用失败即置 false，之后不再调用（契约“兼容与后端超时兜底”）。 */
  private available = true;
  private inFlight = false;
  /** 上一次报告的水位；同一水位只报告一次，对账后水位前进且仍为空面才再报。 */
  private reportedMark: SurfaceMark | null = null;
  /**
   * 宿主最近一次说的是“提示面已空”（退场动画结束）还是“有内容”。控制器自己的视图在退场动画开始时就变空，
   * 只凭它补报会在新一轮还在淡出时提前隐藏窗口；补报必须等宿主确认空面。
   */
  private hostEmpty = false;

  constructor(private readonly client: AutoFitToastClient) {}

  state(): { available: boolean; inFlight: boolean } {
    return { available: this.available, inFlight: this.inFlight };
  }

  markHostEmpty(): void {
    this.hostEmpty = true;
  }

  markHostVisible(): void {
    this.hostEmpty = false;
  }

  resetForSession(): void {
    this.reportedMark = null;
    this.inFlight = false;
  }

  /** incoming 是已报告过的那一轮的 expired，且修订高于已报的修订。 */
  isSameRoundExpiryAfterReport(incoming: AutoFitToastSnapshot): boolean {
    const reported = this.reportedMark;
    return (
      incoming.phase === "expired" &&
      reported !== null &&
      reported.sessionId === incoming.sessionId &&
      reported.toastSeq === incoming.toastSeq &&
      incoming.revision > reported.revision
    );
  }

  tryReport(getContext: () => SurfaceReportContext): void {
    const ctx = getContext();
    if (ctx.disposed || !this.available || this.inFlight || !ctx.synced || !this.hostEmpty || !ctx.empty) {
      return;
    }
    const { high } = ctx;
    if (high === null) {
      // 本会话只见过 toast: null：拉取的 null 不带会话标识，无从报告；提示窗也从未因提示显示过。
      return;
    }
    const mark: SurfaceMark = { sessionId: high.sessionId, toastSeq: high.toastSeq, revision: high.revision };
    if (sameMark(mark, this.reportedMark)) {
      return;
    }
    const sent: ReportToastSurfaceEmptyRequest = {
      sessionId: high.sessionId,
      lastToastSeq: high.toastSeq,
      lastRevision: high.revision,
    };
    const { epoch } = ctx;
    this.reportedMark = mark;
    this.inFlight = true;
    this.client.reportToastSurfaceEmpty(sent).then(
      (response) => {
        if (ctx.isDisposed() || !ctx.isCurrentEpoch(epoch)) {
          return;
        }
        this.inFlight = false;
        this.applyResponse(response, sent, getContext);
      },
      (error: unknown) => {
        if (ctx.isDisposed() || !ctx.isCurrentEpoch(epoch)) {
          return;
        }
        this.inFlight = false;
        this.available = false;
        ctx.onError("report_toast_surface_empty", error);
      },
    );
  }

  private applyResponse(
    response: ReportToastSurfaceEmptyResponse,
    sent: ReportToastSurfaceEmptyRequest,
    getContext: () => SurfaceReportContext,
  ): void {
    const ctx = getContext();
    const incoming = response.toast;
    if (incoming === null) {
      if (response.result === "stale_state") {
        ctx.reconcile({ sessionId: sent.sessionId, toastSeq: sent.lastToastSeq, revision: sent.lastRevision });
        return;
      }
    } else if (ctx.updateRetained(incoming)) {
      ctx.render();
    } else if (ctx.decideAccept(incoming)) {
      ctx.accept(incoming);
    }
    if (
      response.result === "hidden" &&
      incoming !== null &&
      incoming.sessionId === sent.sessionId &&
      incoming.toastSeq === sent.lastToastSeq
    ) {
      // 后端已在这一轮隐藏：它顺带把到期的 shown 推进为 expired（修订 +1）不算新水位，不为此再报。
      this.reportedMark = {
        sessionId: incoming.sessionId,
        toastSeq: incoming.toastSeq,
        revision: incoming.revision,
      };
    }
    // 在途期间水位前进（新一轮已显示并退场完毕、迟到 hold、后端推进为终态）且宿主仍是空面：按新水位补报一次。
    this.tryReport(getContext);
  }
}
