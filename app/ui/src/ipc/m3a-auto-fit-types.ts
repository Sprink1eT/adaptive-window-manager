/** 一次连续悬停最多暂停的时长（毫秒，#214）：resumeAtMs = startedAtMs + 此值。 */
export const AUTO_FIT_HOLD_PAUSE_CAP_MS = 30000;
/** 每次续租把原生兜底至少推迟到 now + 此值（毫秒，#214）。 */
export const TOAST_SURFACE_LEASE_GRACE_MS = 15000;
/** 前端续租的最大间隔（毫秒，#214）。 */
export const TOAST_SURFACE_LEASE_INTERVAL_MAX_MS = 10000;

export const AUTO_FIT_TOAST_PHASES = [
  "shown",
  "consumed",
  "expired",
  "superseded",
  "undo_failed",
  "closed",
] as const;
export const UNDO_AUTO_FIT_TOAST_RESULTS = [
  "undone",
  "undo_failed_retry_required",
  "already_consumed",
  "expired",
  "superseded",
  "stale_state",
  "busy",
] as const;
export const AUTO_FIT_HOLD_ACTIONS = ["hold", "release"] as const;
export const AUTO_FIT_HOLD_RESULTS = [
  "held",
  "already_held",
  "released",
  "already_released",
  "expired",
  "superseded",
  "already_consumed",
  "stale_state",
] as const;
export const OPEN_MAIN_FOR_UNDO_RESULTS = [
  "opened",
  "not_failed",
  "expired",
  "superseded",
  "stale_state",
] as const;
export const REPORT_TOAST_SURFACE_EMPTY_RESULTS = ["hidden", "still_active", "stale_state"] as const;
export const DISMISS_AUTO_FIT_TOAST_RESULTS = [
  "dismissed",
  "already_dismissed",
  "already_ended",
  "stale_state",
] as const;
export const RENEW_TOAST_SURFACE_LEASE_RESULTS = ["renewed", "not_needed", "stale_state"] as const;
export const AUTO_FIT_FAILURE_CATEGORIES = [
  "window_closed",
  "blocked_by_system",
  "moved_by_user",
  "unknown",
] as const;

export const FORBIDDEN_FIELDS = [
  "title",
  "windowTitle",
  "appName",
  "appId",
  "appPath",
  "path",
  "url",
  "hwnd",
  "pid",
  "processId",
  "handle",
  "windowId",
  "visibleBounds",
  "iconUrl",
  "iconPath",
  "previewRef",
  "screenshot",
  "screenshotPath",
  "uia",
  "keyContent",
  "contentText",
  "x",
  "y",
  "left",
  "top",
  "right",
  "bottom",
  "position",
  "origin",
  "bounds",
  "rect",
  "workArea",
  "screenSize",
  "monitorRect",
  "appKey",
  "undoState",
  "lastFailure",
  "reasonCode",
] as const;

export type AutoFitToastPhase = (typeof AUTO_FIT_TOAST_PHASES)[number];
export type UndoAutoFitToastResult = (typeof UNDO_AUTO_FIT_TOAST_RESULTS)[number];
export type AutoFitHoldAction = (typeof AUTO_FIT_HOLD_ACTIONS)[number];
export type AutoFitHoldResult = (typeof AUTO_FIT_HOLD_RESULTS)[number];
export type OpenMainForUndoResult = (typeof OPEN_MAIN_FOR_UNDO_RESULTS)[number];
export type ReportToastSurfaceEmptyResult =
  (typeof REPORT_TOAST_SURFACE_EMPTY_RESULTS)[number];
export type AutoFitFailureCategory = (typeof AUTO_FIT_FAILURE_CATEGORIES)[number];
export type DismissAutoFitToastResult = (typeof DISMISS_AUTO_FIT_TOAST_RESULTS)[number];
export type RenewToastSurfaceLeaseResult = (typeof RENEW_TOAST_SURFACE_LEASE_RESULTS)[number];

export interface AutoFitSnapshot {
  contractVersion: string;
  sessionId: string;
  switchEnabled: boolean;
  paused: boolean;
  effectiveEnabled: boolean;
  stateVersion: number;
  changedAtMs: number;
}

/** 适配后窗口尺寸（逻辑像素正整数）。只能出现于 fittedSize 内，严禁携带位置或身份。 */
export interface FittedSize {
  width: number;
  height: number;
}

/** 一次悬停暂停（#214）：只在 held 为 true 时出现。 */
export interface AutoFitToastHold {
  startedAtMs: number;
  resumeAtMs: number;
  remainingMs: number;
}

export interface AutoFitToastSnapshot {
  contractVersion: string;
  sessionId: string;
  toastId: string;
  toastSeq: number;
  undoToken: string;
  revision: number;
  phase: AutoFitToastPhase;
  held: boolean;
  issuedAtMs: number;
  expiresAtMs: number | null;
  affectedCount: number;
  changedAtMs: number;
  fittedSize?: FittedSize;
  failureCategory?: AutoFitFailureCategory;
  /** 悬停暂停详情（#214），held 为 true 时必带。 */
  hold?: AutoFitToastHold;
  /** 签发时的寿命（#214，可选），只用于画倒计时条，undo_failed 不带。 */
  lifetimeMs?: number;
  /** 用户点 × 关闭过（#214），只取 true，只出现在 expired、undo_failed、closed。 */
  dismissed?: true;
}

export interface UndoAutoFitToastRequest {
  sessionId: string;
  toastId: string;
  undoToken: string;
  expectedRevision: number;
}

export interface UndoAutoFitToastResponse {
  result: UndoAutoFitToastResult;
  toast: AutoFitToastSnapshot | null;
}

export interface SetAutoFitToastHoldRequest extends UndoAutoFitToastRequest {
  action: AutoFitHoldAction;
}

export interface SetAutoFitToastHoldResponse {
  result: AutoFitHoldResult;
  toast: AutoFitToastSnapshot | null;
}

export type OpenMainForUndoRequest = UndoAutoFitToastRequest;

export interface OpenMainForUndoResponse {
  result: OpenMainForUndoResult;
  toast: AutoFitToastSnapshot | null;
}

/** 空面报告水位：前端已观察到的最高 (toastSeq, revision)，只许同时为 0 或同时 ≥1。 */
export interface ReportToastSurfaceEmptyRequest {
  surfaceEpoch: string;
  sessionId: string;
  lastToastSeq: number;
  lastRevision: number;
}

export interface ReportToastSurfaceEmptyResponse {
  result: ReportToastSurfaceEmptyResult;
  toast: AutoFitToastSnapshot | null;
}

export type DismissAutoFitToastRequest = UndoAutoFitToastRequest;

export interface DismissAutoFitToastResponse {
  result: DismissAutoFitToastResult;
  toast: AutoFitToastSnapshot | null;
}

/** 提示面租约请求（#214）：水位两项都必须 ≥1。 */
export interface RenewToastSurfaceLeaseRequest {
  surfaceEpoch: string;
  sessionId: string;
  lastToastSeq: number;
  lastRevision: number;
}

export interface RenewToastSurfaceLeaseResponse {
  result: RenewToastSurfaceLeaseResult;
}

export interface GetAutoFitStateResponse {
  autoFitState: AutoFitSnapshot;
}

export interface GetAutoFitToastStateResponse {
  toast: AutoFitToastSnapshot | null;
  retainedFailures?: AutoFitToastSnapshot[];
  /**
   * 提示页文档代次（#244）：支持高度报告的后端才附加，缺省表示旧后端，前端不发高度。
   * 只用来拒绝旧文档的高度报告，不替代鉴权，不写日志。
   */
  surfaceEpoch?: string;
}

/** 文档代次：32 位小写十六进制不透明字符串（#244）。 */
