// M3a 自动适配的前端调用接口（#171）：提示窗与主窗各拿一个最小接口，
// 按契约授权矩阵拆开——提示窗只碰提示的 7 条命令与提示事件，主窗只读开关快照。
// 真实适配器直调 Tauri invoke/listen，结果先过 m3a-auto-fit-shapes 的校验器；
// 命令与事件由 #170 注册，注册前真实调用会被 Tauri 拒绝，收敛为契约错误。
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

import type { Unsubscribe } from "./client";
import { invalidRequestError, invalidResponseError, toIpcError } from "./errors";
import {
  parseAutoFitSnapshot,
  parseAutoFitToastSnapshot,
  parseDismissAutoFitToastResponse,
  parseGetAutoFitStateResponse,
  parseGetAutoFitToastStateResponse,
  parseOpenMainForUndoResponse,
  parseRenewToastSurfaceLeaseResponse,
  parseReportToastSurfaceEmptyResponse,
  parseSetAutoFitToastHoldResponse,
  parseUndoAutoFitToastResponse,
  type AutoFitSnapshot,
  type AutoFitToastSnapshot,
  type DismissAutoFitToastRequest,
  type DismissAutoFitToastResponse,
  type GetAutoFitStateResponse,
  type GetAutoFitToastStateResponse,
  type OpenMainForUndoRequest,
  type OpenMainForUndoResponse,
  type RenewToastSurfaceLeaseRequest,
  type RenewToastSurfaceLeaseResponse,
  type ReportToastSurfaceEmptyRequest,
  type ReportToastSurfaceEmptyResponse,
  type SetAutoFitToastHoldRequest,
  type SetAutoFitToastHoldResponse,
  type UndoAutoFitToastRequest,
  type UndoAutoFitToastResponse,
} from "./m3a-auto-fit-shapes";
import {
  parseReportToastSurfaceHeightRequest,
  parseReportToastSurfaceHeightResponse,
  type ReportToastSurfaceHeightRequest,
  type ReportToastSurfaceHeightResponse,
} from "./m3a-toast-height-shapes";

/** M3a 事件名（契约拟注册，定向投递：开关事件只到 main，提示事件只到 auto-fit-toast）。 */
export const AUTO_FIT_EVENTS = {
  stateChanged: "ipc://auto-fit-state-changed",
  toastChanged: "ipc://auto-fit-toast-changed",
} as const;

/** 提示窗的 Tauri 窗口标签（契约拟定，#170 核实实际形态）。 */
export const AUTO_FIT_TOAST_LABEL = "auto-fit-toast";

/** 提示窗可用的全部能力。没有任何激活/聚焦本窗的方法：不抢焦点由原生端保证，前端不得请求。 */
export interface AutoFitToastClient {
  getToastState(): Promise<GetAutoFitToastStateResponse>;
  /** 仅原生宿主提供注入标识时才尝试有限补拉。 */
  hasInjectedSurfaceEpoch?(): boolean;
  undoToast(request: UndoAutoFitToastRequest): Promise<UndoAutoFitToastResponse>;
  setToastHold(request: SetAutoFitToastHoldRequest): Promise<SetAutoFitToastHoldResponse>;
  /** 只在失败提示上由用户点击触发；由原生端打开并聚焦主窗撤销处，提示窗自身不激活。 */
  openMainForUndo(request: OpenMainForUndoRequest): Promise<OpenMainForUndoResponse>;
  /** 提示面已空（含退场动画结束、叠放里也没有旧提示）时报告已观察水位，由后端复核后不激活地隐藏提示窗。 */
  reportToastSurfaceEmpty(request: ReportToastSurfaceEmptyRequest): Promise<ReportToastSurfaceEmptyResponse>;
  /**
   * 报告非空卡片栈的实际内容高度（#244），由原生端复核后收缩或扩展提示宿主。
   * 只给高度，不给宽度、位置或 DPI；不授予前端任何窗口控制权。
   * 可选：不实现的适配器（旧测试桩、演示）等同旧后端，前端沿用原布局、不发高度。
   */
  reportToastSurfaceHeight?(request: ReportToastSurfaceHeightRequest): Promise<ReportToastSurfaceHeightResponse>;
  onToastChanged(handler: (toast: AutoFitToastSnapshot) => void): Promise<Unsubscribe>;
  /** 关闭一张卡（#214）。可选：旧后端或测试替身没有时，× 只在本地移除。 */
  dismissToast?(request: DismissAutoFitToastRequest): Promise<DismissAutoFitToastResponse>;
  /** 提示面租约（#214）。可选：没有时不续租，旧卡可能被原生兜底提前收走。 */
  renewToastSurfaceLease?(request: RenewToastSurfaceLeaseRequest): Promise<RenewToastSurfaceLeaseResponse>;
}

/** 主窗只读的开关快照。切换命令契约不设（托盘是唯一入口，写入留到 M5）。 */
export interface AutoFitMainClient {
  getAutoFitState(): Promise<GetAutoFitStateResponse>;
  onAutoFitStateChanged(handler: (state: AutoFitSnapshot) => void): Promise<Unsubscribe>;
}

async function call<T>(command: string, request: unknown, parse: (value: unknown) => T): Promise<T> {
  let raw: unknown;
  try {
    raw = await invoke(command, { request });
  } catch (error) {
    throw toIpcError(error);
  }
  try {
    return parse(raw);
  } catch {
    throw invalidResponseError();
  }
}

/** 订阅事件：负载过校验器才回调，违规负载只记字段路径，不回显内容。 */
async function subscribe<T>(
  eventName: string,
  parse: (value: unknown) => T,
  handler: (value: T) => void,
): Promise<Unsubscribe> {
  const unlisten = await listen(eventName, (event) => {
    let parsed: T;
    try {
      parsed = parse(event.payload);
    } catch {
      console.warn("IPC 事件契约违规", { eventName });
      return;
    }
    handler(parsed);
  });
  return () => {
    unlisten();
  };
}

export class TauriAutoFitToastClient implements AutoFitToastClient {
  hasInjectedSurfaceEpoch(): boolean {
    const epoch = (window as Window & { __awmSurfaceEpoch?: unknown }).__awmSurfaceEpoch;
    return typeof epoch === "string" && /^[0-9a-f]{32}$/.test(epoch);
  }

  getToastState(): Promise<GetAutoFitToastStateResponse> {
    const epoch = (window as Window & { __awmSurfaceEpoch?: unknown }).__awmSurfaceEpoch;
    return call("get_auto_fit_toast_state", typeof epoch === "string" ? { surfaceEpoch: epoch } : {}, parseGetAutoFitToastStateResponse).then((response) => {
      if (response.surfaceEpoch !== undefined && response.surfaceEpoch !== epoch) throw invalidResponseError();
      return response;
    });
  }

  undoToast(request: UndoAutoFitToastRequest): Promise<UndoAutoFitToastResponse> {
    return call("undo_auto_fit_toast", request, parseUndoAutoFitToastResponse);
  }

  setToastHold(request: SetAutoFitToastHoldRequest): Promise<SetAutoFitToastHoldResponse> {
    return call("set_auto_fit_toast_hold", request, parseSetAutoFitToastHoldResponse);
  }

  openMainForUndo(request: OpenMainForUndoRequest): Promise<OpenMainForUndoResponse> {
    return call("open_main_for_undo", request, parseOpenMainForUndoResponse);
  }

  reportToastSurfaceEmpty(request: ReportToastSurfaceEmptyRequest): Promise<ReportToastSurfaceEmptyResponse> {
    return call("report_toast_surface_empty", request, parseReportToastSurfaceEmptyResponse);
  }

  reportToastSurfaceHeight(request: ReportToastSurfaceHeightRequest): Promise<ReportToastSurfaceHeightResponse> {
    // 发送前按精确键集自检：形状不合的请求不上线缆。
    try {
      parseReportToastSurfaceHeightRequest(request);
    } catch {
      return Promise.reject(invalidRequestError());
    }
    return call("report_toast_surface_height", request, parseReportToastSurfaceHeightResponse);
  }

  onToastChanged(handler: (toast: AutoFitToastSnapshot) => void): Promise<Unsubscribe> {
    return subscribe(AUTO_FIT_EVENTS.toastChanged, parseAutoFitToastSnapshot, handler);
  }

  dismissToast(request: DismissAutoFitToastRequest): Promise<DismissAutoFitToastResponse> {
    return call("dismiss_auto_fit_toast", request, parseDismissAutoFitToastResponse);
  }

  renewToastSurfaceLease(request: RenewToastSurfaceLeaseRequest): Promise<RenewToastSurfaceLeaseResponse> {
    return call("renew_toast_surface_lease", request, parseRenewToastSurfaceLeaseResponse);
  }
}

export class TauriAutoFitMainClient implements AutoFitMainClient {
  getAutoFitState(): Promise<GetAutoFitStateResponse> {
    return call("get_auto_fit_state", {}, parseGetAutoFitStateResponse);
  }

  onAutoFitStateChanged(handler: (state: AutoFitSnapshot) => void): Promise<Unsubscribe> {
    return subscribe(AUTO_FIT_EVENTS.stateChanged, parseAutoFitSnapshot, handler);
  }
}
