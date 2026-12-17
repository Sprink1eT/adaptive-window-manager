// M3a 契约线缆形状（生产与测试共用）：类型、枚举、禁用字段清单与运行时校验器。
// 从测试镜像 m3a-auto-fit-mirror.ts 原样拆出（#171），让提示窗与主窗在生产里
// 复用同一套校验，不另写一份；镜像只保留共享样例加载与失败分类映射（测试用）。
// 与 Rust 侧 m3a_contract_fixture/shapes.rs 逐字段对应，字段真源仍是共享样例。
import {
  boolOf,
  enumOf,
  fail,
  recordOf,
  stringOf,
  uIntOf,
} from "./primitives";
import { CONTRACT_VERSION } from "./types";
import { isContractCompatible } from "./validate";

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
  /**
   * 提示页文档代次（#244）：支持高度报告的后端才附加，缺省表示旧后端，前端不发高度。
   * 只用来拒绝旧文档的高度报告，不替代鉴权，不写日志。
   */
  surfaceEpoch?: string;
}

/** 文档代次：32 位小写十六进制不透明字符串（#244）。 */
const SURFACE_EPOCH_PATTERN = /^[0-9a-f]{32}$/;

export function parseSurfaceEpoch(value: unknown, field: string): string {
  const text = stringOf(value, field);
  if (!SURFACE_EPOCH_PATTERN.test(text)) {
    fail(field);
  }
  return text;
}

const FORBIDDEN = new Set<string>(FORBIDDEN_FIELDS);

export function assertNoForbiddenKeys(value: unknown, field: string): void {
  if (Array.isArray(value)) {
    value.forEach((item, index) => assertNoForbiddenKeys(item, `${field}[${index}]`));
    return;
  }
  if (typeof value !== "object" || value === null) {
    return;
  }
  for (const [key, item] of Object.entries(value)) {
    if (FORBIDDEN.has(key)) {
      fail(`${field}.${key}`);
    }
    assertNoForbiddenKeys(item, `${field}.${key}`);
  }
}

function eventVersion(value: unknown): string {
  const version = stringOf(value, "contractVersion");
  if (!isContractCompatible(version, CONTRACT_VERSION)) {
    fail("contractVersion");
  }
  return version;
}

function nonEmpty(value: unknown, field: string): string {
  const text = stringOf(value, field);
  if (text.length === 0) {
    fail(field);
  }
  return text;
}

function positive(value: unknown, field: string): number {
  const number = uIntOf(value, field);
  if (number < 1) {
    fail(field);
  }
  return number;
}

export function parseAutoFitSnapshot(value: unknown): AutoFitSnapshot {
  assertNoForbiddenKeys(value, "autoFitState");
  const raw = recordOf(value, "autoFitState");
  const switchEnabled = boolOf(raw.switchEnabled, "autoFitState.switchEnabled");
  const paused = boolOf(raw.paused, "autoFitState.paused");
  const effectiveEnabled = boolOf(raw.effectiveEnabled, "autoFitState.effectiveEnabled");
  if (effectiveEnabled !== (switchEnabled && !paused)) {
    fail("autoFitState.effectiveEnabled");
  }
  return {
    contractVersion: eventVersion(raw.contractVersion),
    sessionId: nonEmpty(raw.sessionId, "autoFitState.sessionId"),
    switchEnabled,
    paused,
    effectiveEnabled,
    stateVersion: positive(raw.stateVersion, "autoFitState.stateVersion"),
    changedAtMs: uIntOf(raw.changedAtMs, "autoFitState.changedAtMs"),
  };
}

function assertExactKeys(raw: Record<string, unknown>, keys: readonly string[], field: string): void {
  const actual = Object.keys(raw);
  if (actual.length !== keys.length || !keys.every((key) => actual.includes(key))) {
    fail(field);
  }
}

function parseHold(value: unknown, issuedAtMs: number, expiresAtMs: number | null): AutoFitToastHold {
  const raw = recordOf(value, "toast.hold");
  assertExactKeys(raw, ["startedAtMs", "resumeAtMs", "remainingMs"], "toast.hold");
  const hold = {
    startedAtMs: uIntOf(raw.startedAtMs, "toast.hold.startedAtMs"),
    resumeAtMs: uIntOf(raw.resumeAtMs, "toast.hold.resumeAtMs"),
    remainingMs: positive(raw.remainingMs, "toast.hold.remainingMs"),
  };
  if (hold.startedAtMs < issuedAtMs) {
    fail("toast.hold.startedAtMs");
  }
  if (hold.resumeAtMs !== hold.startedAtMs + AUTO_FIT_HOLD_PAUSE_CAP_MS) {
    fail("toast.hold.resumeAtMs");
  }
  if (expiresAtMs !== hold.resumeAtMs + hold.remainingMs) {
    fail("toast.expiresAtMs");
  }
  return hold;
}

function parseFittedSize(value: unknown): FittedSize {
  const raw = recordOf(value, "toast.fittedSize");
  const keys = Object.keys(raw);
  if (keys.length !== 2 || !keys.includes("width") || !keys.includes("height")) {
    fail("toast.fittedSize");
  }
  return {
    width: positive(raw.width, "toast.fittedSize.width"),
    height: positive(raw.height, "toast.fittedSize.height"),
  };
}

export function parseAutoFitToastSnapshot(value: unknown): AutoFitToastSnapshot {
  assertNoForbiddenKeys(value, "toast");
  const raw = recordOf(value, "toast");
  const phase = enumOf(raw.phase, "toast.phase", AUTO_FIT_TOAST_PHASES);
  const issuedAtMs = uIntOf(raw.issuedAtMs, "toast.issuedAtMs");
  const expiresAtMs =
    raw.expiresAtMs === null ? null : uIntOf(raw.expiresAtMs, "toast.expiresAtMs");
  const held = boolOf(raw.held, "toast.held");
  const failureCategory =
    raw.failureCategory === undefined
      ? undefined
      : enumOf(raw.failureCategory, "toast.failureCategory", AUTO_FIT_FAILURE_CATEGORIES);
  if (phase === "undo_failed") {
    if (expiresAtMs !== null || failureCategory === undefined) {
      fail("toast.expiresAtMs");
    }
  } else if (expiresAtMs === null || failureCategory !== undefined) {
    fail("toast.failureCategory");
  }
  if (expiresAtMs !== null && expiresAtMs <= issuedAtMs) {
    fail("toast.expiresAtMs");
  }
  if (held && phase !== "shown") {
    fail("toast.held");
  }
  if (held !== (raw.hold !== undefined)) {
    fail("toast.hold");
  }
  const hold = held ? parseHold(raw.hold, issuedAtMs, expiresAtMs) : undefined;
  let lifetimeMs: number | undefined;
  if (raw.lifetimeMs !== undefined) {
    if (phase === "undo_failed") {
      fail("toast.lifetimeMs");
    }
    lifetimeMs = positive(raw.lifetimeMs, "toast.lifetimeMs");
  }
  if (raw.dismissed !== undefined) {
    if (raw.dismissed !== true || !["expired", "undo_failed", "closed"].includes(phase)) {
      fail("toast.dismissed");
    }
  }
  const snapshot: AutoFitToastSnapshot = {
    contractVersion: eventVersion(raw.contractVersion),
    sessionId: nonEmpty(raw.sessionId, "toast.sessionId"),
    toastId: nonEmpty(raw.toastId, "toast.toastId"),
    toastSeq: positive(raw.toastSeq, "toast.toastSeq"),
    undoToken: nonEmpty(raw.undoToken, "toast.undoToken"),
    revision: positive(raw.revision, "toast.revision"),
    phase,
    held,
    issuedAtMs,
    expiresAtMs,
    affectedCount: positive(raw.affectedCount, "toast.affectedCount"),
    changedAtMs: uIntOf(raw.changedAtMs, "toast.changedAtMs"),
  };
  if (raw.fittedSize !== undefined && raw.fittedSize !== null) {
    snapshot.fittedSize = parseFittedSize(raw.fittedSize);
  }
  if (failureCategory !== undefined) {
    snapshot.failureCategory = failureCategory;
  }
  if (hold !== undefined) {
    snapshot.hold = hold;
  }
  if (lifetimeMs !== undefined) {
    snapshot.lifetimeMs = lifetimeMs;
  }
  if (raw.dismissed === true) {
    snapshot.dismissed = true;
  }
  return snapshot;
}

/** M3a 空请求（get_*）：只拒绝禁用隐私字段，其余未知字段按 v1 加法规则忽略。 */
export function parseM3aEmptyRequest(value: unknown): Record<string, never> {
  assertNoForbiddenKeys(value, "request");
  recordOf(value, "request");
  return {};
}

function parseBoundRequest(value: unknown): UndoAutoFitToastRequest {
  assertNoForbiddenKeys(value, "request");
  const raw = recordOf(value, "request");
  return {
    sessionId: nonEmpty(raw.sessionId, "request.sessionId"),
    toastId: nonEmpty(raw.toastId, "request.toastId"),
    undoToken: nonEmpty(raw.undoToken, "request.undoToken"),
    expectedRevision: positive(raw.expectedRevision, "request.expectedRevision"),
  };
}

export function parseUndoAutoFitToastRequest(value: unknown): UndoAutoFitToastRequest {
  return parseBoundRequest(value);
}

export function parseOpenMainForUndoRequest(value: unknown): OpenMainForUndoRequest {
  return parseBoundRequest(value);
}

/** 关闭请求（#214）：绑定四字段，精确键集。 */
export function parseDismissAutoFitToastRequest(value: unknown): DismissAutoFitToastRequest {
  const base = parseBoundRequest(value);
  assertExactKeys(recordOf(value, "request"), ["sessionId", "toastId", "undoToken", "expectedRevision"], "request");
  return base;
}

export function parseSetAutoFitToastHoldRequest(value: unknown): SetAutoFitToastHoldRequest {
  const base = parseBoundRequest(value);
  const raw = recordOf(value, "request");
  return { ...base, action: enumOf(raw.action, "request.action", AUTO_FIT_HOLD_ACTIONS) };
}

export function parseGetAutoFitStateResponse(value: unknown): GetAutoFitStateResponse {
  assertNoForbiddenKeys(value, "response");
  const raw = recordOf(value, "response");
  return { autoFitState: parseAutoFitSnapshot(raw.autoFitState) };
}

export function parseGetAutoFitToastStateResponse(value: unknown): GetAutoFitToastStateResponse {
  assertNoForbiddenKeys(value, "response");
  const raw = recordOf(value, "response");
  const response: GetAutoFitToastStateResponse = {
    toast: raw.toast === null ? null : parseAutoFitToastSnapshot(raw.toast),
  };
  // 旧后端不带此键：按 v1 沿用原布局。键存在但值非法（含 null、空串）整份响应按校验失败处理。
  if (Object.hasOwn(raw, "surfaceEpoch")) {
    response.surfaceEpoch = parseSurfaceEpoch(raw.surfaceEpoch, "response.surfaceEpoch");
  }
  return response;
}

function toastOf(raw: Record<string, unknown>): AutoFitToastSnapshot | null {
  return raw.toast === null ? null : parseAutoFitToastSnapshot(raw.toast);
}

function requireToastPhase(
  response: { toast: AutoFitToastSnapshot | null },
  allowed: readonly AutoFitToastPhase[],
): AutoFitToastSnapshot {
  const toast = response.toast;
  if (toast === null || !allowed.includes(toast.phase)) {
    fail("response.toast.phase");
  }
  return toast;
}

export function parseUndoAutoFitToastResponse(value: unknown): UndoAutoFitToastResponse {
  assertNoForbiddenKeys(value, "response");
  const raw = recordOf(value, "response");
  const response: UndoAutoFitToastResponse = {
    result: enumOf(raw.result, "response.result", UNDO_AUTO_FIT_TOAST_RESULTS),
    toast: toastOf(raw),
  };
  if (response.result === "stale_state") {
    return response;
  }
  if (response.result === "undone") {
    requireToastPhase(response, ["consumed"]);
  } else if (response.result === "undo_failed_retry_required") {
    requireToastPhase(response, ["undo_failed"]);
  } else if (response.result === "already_consumed") {
    requireToastPhase(response, ["consumed", "undo_failed", "closed"]);
  } else if (response.result === "expired") {
    requireToastPhase(response, ["expired"]);
  } else if (response.result === "superseded") {
    requireToastPhase(response, ["superseded"]);
  } else {
    requireToastPhase(response, ["shown"]);
  }
  return response;
}

export function parseSetAutoFitToastHoldResponse(value: unknown): SetAutoFitToastHoldResponse {
  assertNoForbiddenKeys(value, "response");
  const raw = recordOf(value, "response");
  const response: SetAutoFitToastHoldResponse = {
    result: enumOf(raw.result, "response.result", AUTO_FIT_HOLD_RESULTS),
    toast: toastOf(raw),
  };
  if (response.result === "stale_state") {
    return response;
  }
  if (response.result === "held" || response.result === "already_held") {
    if (!requireToastPhase(response, ["shown"]).held) {
      fail("response.toast.held");
    }
  } else if (response.result === "released" || response.result === "already_released") {
    if (requireToastPhase(response, ["shown"]).held) {
      fail("response.toast.held");
    }
  } else if (response.result === "expired") {
    requireToastPhase(response, ["expired"]);
  } else if (response.result === "superseded") {
    requireToastPhase(response, ["superseded"]);
  } else {
    requireToastPhase(response, ["consumed", "undo_failed", "closed"]);
  }
  return response;
}

export function parseOpenMainForUndoResponse(value: unknown): OpenMainForUndoResponse {
  assertNoForbiddenKeys(value, "response");
  const raw = recordOf(value, "response");
  const response: OpenMainForUndoResponse = {
    result: enumOf(raw.result, "response.result", OPEN_MAIN_FOR_UNDO_RESULTS),
    toast: toastOf(raw),
  };
  if (response.result === "stale_state") {
    return response;
  }
  if (response.result === "opened") {
    requireToastPhase(response, ["undo_failed"]);
  } else if (response.result === "not_failed") {
    requireToastPhase(response, ["shown", "consumed", "closed"]);
  } else if (response.result === "expired") {
    requireToastPhase(response, ["expired"]);
  } else {
    requireToastPhase(response, ["superseded"]);
  }
  return response;
}

export function parseReportToastSurfaceEmptyRequest(
  value: unknown,
): ReportToastSurfaceEmptyRequest {
  assertNoForbiddenKeys(value, "request");
  const raw = recordOf(value, "request");
  const lastToastSeq = uIntOf(raw.lastToastSeq, "request.lastToastSeq");
  const lastRevision = uIntOf(raw.lastRevision, "request.lastRevision");
  if ((lastToastSeq === 0) !== (lastRevision === 0)) {
    fail("request.lastToastSeq");
  }
  return {
    sessionId: nonEmpty(raw.sessionId, "request.sessionId"),
    lastToastSeq,
    lastRevision,
  };
}

export function parseReportToastSurfaceEmptyResponse(
  value: unknown,
): ReportToastSurfaceEmptyResponse {
  assertNoForbiddenKeys(value, "response");
  const raw = recordOf(value, "response");
  const response: ReportToastSurfaceEmptyResponse = {
    result: enumOf(raw.result, "response.result", REPORT_TOAST_SURFACE_EMPTY_RESULTS),
    toast: toastOf(raw),
  };
  if (response.result === "stale_state") {
    return response;
  }
  if (response.result === "hidden") {
    const terminalPhases: readonly AutoFitToastPhase[] = [
      "consumed",
      "expired",
      "superseded",
      "closed",
    ];
    const toast = response.toast;
    const dismissedFailure = toast?.phase === "undo_failed" && toast.dismissed === true;
    if (toast !== null && !terminalPhases.includes(toast.phase) && !dismissedFailure) {
      fail("response.toast.phase");
    }
  } else if (requireToastPhase(response, ["shown", "undo_failed"]).dismissed === true) {
    fail("response.toast.dismissed");
  }
  return response;
}

export function parseDismissAutoFitToastResponse(value: unknown): DismissAutoFitToastResponse {
  assertNoForbiddenKeys(value, "response");
  const raw = recordOf(value, "response");
  assertExactKeys(raw, ["result", "toast"], "response");
  const response: DismissAutoFitToastResponse = {
    result: enumOf(raw.result, "response.result", DISMISS_AUTO_FIT_TOAST_RESULTS),
    toast: toastOf(raw),
  };
  if (response.result === "stale_state") {
    return response;
  }
  if (response.result === "dismissed") {
    if (requireToastPhase(response, ["expired", "undo_failed"]).dismissed !== true) {
      fail("response.toast.dismissed");
    }
  } else if (response.result === "already_dismissed") {
    if (requireToastPhase(response, ["expired", "undo_failed", "closed"]).dismissed !== true) {
      fail("response.toast.dismissed");
    }
  } else if (
    requireToastPhase(response, ["consumed", "expired", "superseded", "closed"]).dismissed === true
  ) {
    fail("response.toast.dismissed");
  }
  return response;
}

export function parseRenewToastSurfaceLeaseRequest(value: unknown): RenewToastSurfaceLeaseRequest {
  assertNoForbiddenKeys(value, "request");
  const raw = recordOf(value, "request");
  assertExactKeys(raw, ["sessionId", "lastToastSeq", "lastRevision"], "request");
  return {
    sessionId: nonEmpty(raw.sessionId, "request.sessionId"),
    lastToastSeq: positive(raw.lastToastSeq, "request.lastToastSeq"),
    lastRevision: positive(raw.lastRevision, "request.lastRevision"),
  };
}

export function parseRenewToastSurfaceLeaseResponse(value: unknown): RenewToastSurfaceLeaseResponse {
  assertNoForbiddenKeys(value, "response");
  const raw = recordOf(value, "response");
  assertExactKeys(raw, ["result"], "response");
  return { result: enumOf(raw.result, "response.result", RENEW_TOAST_SURFACE_LEASE_RESULTS) };
}
