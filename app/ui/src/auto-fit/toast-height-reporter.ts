// #244 提示宿主高度报告：把卡片栈的实际内容高度报给原生端，让透明宿主收缩到卡片大小，
// 卡外不再挡住下层窗口的点击。窗口尺寸和位置全由原生端算，前端只报高度。
// 规则见 77 号契约「前端收敛」：
// - 同一帧合并为最后一次测量；水位、文档、实际高度变化或收到定向快照（唤醒）后重报；
// - 空面不报（末卡退出只走空面通知），空面后新内容即使同高也重报；
// - 每次发送捕获身份、水位和序号，只处理仍匹配的最新响应，旧响应丢弃；
// - limited 不重发，inactive 不主动唤起，stale_state 最多重新拉取一次并按新基线重测；
// - 未注册、鉴权被拒或形状不合即停用本文档的高度扩展（同一文档重挂载仍停用，换新文档才恢复）；
//   拒绝也要先核对是最新且匹配的那次发送，旧拒绝晚于新成功时丢弃；其余错误不重试旧序号。
import type { IpcError } from "../ipc/types";
import type {
  ReportToastSurfaceHeightRequest,
  ReportToastSurfaceHeightResponse,
} from "../ipc/m3a-toast-height-shapes";
import { MAX_CONTENT_HEIGHT } from "../ipc/m3a-toast-height-shapes";

/** 发送高度所需的受信基线：文档代次来自受信拉取，水位是最新一轮的已观察水位。 */
export interface ToastHeightBaseline {
  surfaceEpoch: string;
  sessionId: string;
  lastToastSeq: number;
  lastRevision: number;
  /** 定向快照计数：每收到一条有效推送加一，用来在水位不变时也唤醒一次重测。 */
  wake: number;
}

export interface ToastHeightReporterDeps {
  baseline: () => ToastHeightBaseline | null;
  report: (request: ReportToastSurfaceHeightRequest) => Promise<ReportToastSurfaceHeightResponse>;
  /** stale_state 后的一次受信重新拉取。 */
  repull: () => Promise<void>;
  /** 帧调度，返回取消函数；默认 requestAnimationFrame。 */
  requestFrame?: (callback: () => void) => () => void;
  /** 文档内递增序号；默认用本文档全局计数器（组件重挂载不重置）。 */
  nextLayoutSeq?: () => number;
  /** 文档级状态；默认本文档全局一份（组件重挂载沿用，新文档重新加载模块才复位）。 */
  documentState?: ToastHeightDocumentState;
  onError?: (operation: string, error: unknown) => void;
}

/** 文档级高度扩展状态：停用后本文档不再发高度命令。 */
export interface ToastHeightDocumentState {
  disabled: boolean;
}

let documentLayoutSeq = 0;
const documentState: ToastHeightDocumentState = { disabled: false };

/** 本文档的高度报告序号：从 1 起严格递增，重渲染、重挂载、空面、换轮与重新拉取都不重置。 */
export function nextDocumentLayoutSeq(): number {
  documentLayoutSeq += 1;
  return documentLayoutSeq;
}

function defaultFrame(callback: () => void): () => void {
  if (typeof requestAnimationFrame === "function") {
    const handle = requestAnimationFrame(() => callback());
    return () => cancelAnimationFrame(handle);
  }
  const handle = setTimeout(callback, 0);
  return () => clearTimeout(handle);
}

function baselineKey(b: ToastHeightBaseline): string {
  return `${b.surfaceEpoch}|${b.sessionId}|${b.lastToastSeq}|${b.lastRevision}`;
}

/** 这些错误说明本文档用不了高度扩展（未注册、鉴权被拒、形状不合、版本不合）。 */
function disablesExtension(error: unknown): boolean {
  const code = (error as Partial<IpcError> | null)?.code;
  return code !== "internal" && code !== "busy";
}

export class ToastHeightReporter {
  private readonly deps: ToastHeightReporterDeps;
  private readonly requestFrame: (callback: () => void) => () => void;
  private readonly nextLayoutSeq: () => number;
  private height: number | null = null;
  private lastSentKey: string | null = null;
  private latestSeq = 0;
  private forceNext = false;
  private staleRepulledFor: string | null = null;
  private cancelFrame: (() => void) | null = null;
  private readonly document: ToastHeightDocumentState;
  private disposed = false;

  constructor(deps: ToastHeightReporterDeps) {
    this.deps = deps;
    this.requestFrame = deps.requestFrame ?? defaultFrame;
    this.nextLayoutSeq = deps.nextLayoutSeq ?? nextDocumentLayoutSeq;
    this.document = deps.documentState ?? documentState;
  }

  private get disabled(): boolean {
    return this.document.disabled;
  }

  private disable(): void {
    this.document.disabled = true;
    this.cancelFrame?.();
    this.cancelFrame = null;
  }

  /** 视图测得的内容高度（逻辑像素，已向上取整）；null 表示提示面已空或测不出。 */
  setHeight(height: number | null): void {
    if (height === null || !Number.isFinite(height) || height < 1) {
      this.height = null;
      // 空面后新内容即使同高也要重报。
      this.lastSentKey = null;
      return;
    }
    this.height = Math.min(Math.ceil(height), MAX_CONTENT_HEIGHT);
    this.schedule();
  }

  /** 基线（文档代次、水位、唤醒计数）可能变了。 */
  baselineChanged(): void {
    this.schedule();
  }

  isDisabled(): boolean {
    return this.disabled;
  }

  dispose(): void {
    this.disposed = true;
    this.cancelFrame?.();
    this.cancelFrame = null;
  }

  private schedule(): void {
    if (this.disposed || this.disabled || this.cancelFrame !== null) {
      return;
    }
    this.cancelFrame = this.requestFrame(() => {
      this.cancelFrame = null;
      this.flush();
    });
  }

  private flush(): void {
    if (this.disposed || this.disabled || this.height === null) {
      return;
    }
    const baseline = this.deps.baseline();
    if (baseline === null) {
      // 旧后端没有文档代次，或还没见过任何提示：沿用原布局，不发。
      return;
    }
    const key = `${baselineKey(baseline)}|${baseline.wake}|${this.height}`;
    if (key === this.lastSentKey && !this.forceNext) {
      return;
    }
    const layoutSeq = this.nextLayoutSeq();
    if (layoutSeq > Number.MAX_SAFE_INTEGER) {
      this.disable();
      return;
    }
    this.forceNext = false;
    this.lastSentKey = key;
    this.latestSeq = layoutSeq;
    const request: ReportToastSurfaceHeightRequest = {
      sessionId: baseline.sessionId,
      surfaceEpoch: baseline.surfaceEpoch,
      lastToastSeq: baseline.lastToastSeq,
      lastRevision: baseline.lastRevision,
      layoutSeq,
      contentHeight: this.height,
    };
    const sentBaseline = baselineKey(baseline);
    this.deps.report(request).then(
      (response) => this.handleResponse(response, request, sentBaseline),
      (error: unknown) => this.handleError(error, layoutSeq, sentBaseline),
    );
  }

  private isCurrent(layoutSeq: number, sentBaseline: string): boolean {
    if (this.disposed || layoutSeq !== this.latestSeq) {
      return false;
    }
    const now = this.deps.baseline();
    return now !== null && baselineKey(now) === sentBaseline;
  }

  private handleResponse(
    response: ReportToastSurfaceHeightResponse,
    { layoutSeq, surfaceEpoch, sessionId }: ReportToastSurfaceHeightRequest,
    sentBaseline: string,
  ): void {
    if (!this.isCurrent(layoutSeq, sentBaseline) || response.result !== "stale_state") {
      // applied / limited 已核实，不按回读循环重发；inactive 等显示后的定向快照唤醒，不主动轮询。
      return;
    }
    if (this.staleRepulledFor === sentBaseline) {
      return;
    }
    this.staleRepulledFor = sentBaseline;
    this.deps.repull().then(
      () => {
        const now = this.deps.baseline();
        // 重拉允许推进水位；新发送、换代或换会话后，旧拉取不再强制重测。
        if (this.disposed || layoutSeq !== this.latestSeq
            || now?.surfaceEpoch !== surfaceEpoch || now.sessionId !== sessionId) {
          return;
        }
        this.forceNext = true;
        this.schedule();
      },
      (error: unknown) => this.deps.onError?.("get_auto_fit_toast_state", error),
    );
  }

  private handleError(error: unknown, layoutSeq: number, sentBaseline: string): void {
    this.deps.onError?.("report_toast_surface_height", error);
    // 只有仍匹配的最新发送的拒绝才处理：已被更新报告取代、换代换轮或已卸载时丢弃。
    if (this.isCurrent(layoutSeq, sentBaseline) && disablesExtension(error)) {
      this.disable();
    }
  }
}
