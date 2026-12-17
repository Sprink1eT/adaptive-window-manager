// #244 高度报告的模拟后端片段：供 MockAutoFitBackend 组合使用，按契约「原生检查顺序」
// 的前两步判定（形状 → 会话/文档代次/水位/序号 → 可见生命周期），不模拟真实改窗。
// 默认模拟旧后端（无文档代次、命令未注册），前端此时不应发送高度。
import type { AutoFitToastSnapshot } from "./m3a-auto-fit-shapes";
import {
  parseReportToastSurfaceHeightRequest,
  type ReportToastSurfaceHeightRequest,
  type ReportToastSurfaceHeightResponse,
} from "./m3a-toast-height-shapes";
import type { IpcError } from "./types";

/** 契约：内容高上限 256 逻辑像素，超出回 limited。 */
export const MOCK_TOAST_MAX_CONTENT_HEIGHT = 256;

export class MockSurfaceHeight {
  /** 当前提示页文档代次；null 表示旧后端。 */
  epoch: string | null = null;
  /** 宿主是否处在可见生命周期内（隐藏中报告回 inactive）。 */
  visible = true;
  /** 本文档已占用的最大序号。 */
  acceptedLayoutSeq = 0;
  /** 收到的全部报告（含被拒的），测试据此核对序号与水位。 */
  readonly reports: ReportToastSurfaceHeightRequest[] = [];
  /** 最近一次 applied/limited 后宿主的逻辑内容高度。 */
  hostHeight: number | null = null;

  /** 模拟支持本扩展的新后端：之后拉取会带上 epoch。 */
  enable(epoch: string): void {
    this.epoch = epoch;
    this.acceptedLayoutSeq = 0;
  }

  respond(request: ReportToastSurfaceHeightRequest, latest: AutoFitToastSnapshot | null): ReportToastSurfaceHeightResponse {
    this.reports.push({ ...request });
    if (this.epoch === null) {
      throw unregistered();
    }
    try {
      parseReportToastSurfaceHeightRequest(request);
    } catch {
      throw invalidRequest();
    }
    if (
      latest === null ||
      request.sessionId !== latest.sessionId ||
      request.surfaceEpoch !== this.epoch ||
      request.lastToastSeq !== latest.toastSeq ||
      request.lastRevision !== latest.revision ||
      request.layoutSeq <= this.acceptedLayoutSeq
    ) {
      return { result: "stale_state" };
    }
    // 序号一经核对通过即占用，之后无写入也不回退。
    this.acceptedLayoutSeq = request.layoutSeq;
    if (!this.visible) {
      return { result: "inactive" };
    }
    const limited = request.contentHeight > MOCK_TOAST_MAX_CONTENT_HEIGHT;
    this.hostHeight = limited ? MOCK_TOAST_MAX_CONTENT_HEIGHT : request.contentHeight;
    return { result: limited ? "limited" : "applied" };
  }
}

function unregistered(): IpcError {
  return { code: "not_implemented", message: "后端未提供提示高度报告", command: "report_toast_surface_height" };
}

function invalidRequest(): IpcError {
  return { code: "invalid_argument", message: "请求不合契约", field: "request", reason: "invalid_request_shape" };
}
