// M3a 契约测试镜像（仅供 *.test.ts 导入，不被任何生产适配器引用）：
// 形状校验器、线缆类型、失败分类映射与共享样例加载。与 Rust 侧
// m3a_contract_fixture/shapes.rs 逐字段对应；真实运行时（命令注册、权限、
// 提示窗、不激活保证、悬停保活与主窗聚焦执行）不在此声明范围。
import { readFileSync } from "node:fs";
import { dirname, join, sep } from "node:path";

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

function fixturePath(): string {
  const cwd = process.cwd();
  const appDir = cwd.endsWith(`${sep}ui`) ? dirname(cwd) : cwd;
  return join(appDir, "ui", "src", "ipc", "fixtures", "m3a-auto-fit-v1.json");
}

export interface M3aFixture {
  contract_version: string;
  profile: string;
  status: string;
  forbidden_fields: string[];
  failure_category_mapping: Array<{ reasonCode: string; failureCategory: string }>;
  commands: Record<string, { request: unknown; response: unknown }>;
  command_variants: Record<string, Record<string, unknown>>;
  events: Record<string, unknown>;
  enums: Record<string, string[]>;
  errors: unknown[];
  authorization: {
    authorizedCallerLabelsByAction: Record<string, string[]>;
    cases: Array<{ callerLabel: string; action: string; allowed: boolean }>;
  };
  invalid_samples: Array<{ name: string; kind: string; value: unknown }>;
  state_scenarios: Array<{ name: string; steps: unknown[] }>;
}

export const fixture = JSON.parse(readFileSync(fixturePath(), "utf8")) as M3aFixture;

/** 悬停保活硬上限（毫秒）：相对 issuedAtMs，契约常量而非线缆字段。 */
export const AUTO_FIT_HARD_CAP_MS = 60000;
/** release 后的常规短超时（毫秒）：相对后端处理 release 的时刻。 */
export const AUTO_FIT_RELEASE_GRACE_MS = 2000;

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
export type AutoFitFailureCategory = (typeof AUTO_FIT_FAILURE_CATEGORIES)[number];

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

export interface GetAutoFitStateResponse {
  autoFitState: AutoFitSnapshot;
}

export interface GetAutoFitToastStateResponse {
  toast: AutoFitToastSnapshot | null;
}

/**
 * 后端失败原因码到最小脱敏分类的映射（契约表，样例 failure_category_mapping 锁定）：
 * 仅命中表内 reasonCode 才归类，其余（含缺失、非字符串、未识别码）一律 unknown。
 * 原始 reasonCode 只允许存在于 main 的 UndoState 内，绝不进入提示窗形状。
 */
export function failureCategoryForReasonCode(reasonCode: unknown): AutoFitFailureCategory {
  if (typeof reasonCode !== "string") {
    return "unknown";
  }
  const hit = fixture.failure_category_mapping.find((pair) => pair.reasonCode === reasonCode);
  if (hit === undefined) {
    return "unknown";
  }
  return hit.failureCategory as AutoFitFailureCategory;
}

const FORBIDDEN = new Set<string>(FORBIDDEN_FIELDS);

function assertNoForbiddenKeys(value: unknown, field: string): void {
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
  if (expiresAtMs !== null && (expiresAtMs <= issuedAtMs || expiresAtMs > issuedAtMs + AUTO_FIT_HARD_CAP_MS)) {
    fail("toast.expiresAtMs");
  }
  if (held && (phase !== "shown" || expiresAtMs !== issuedAtMs + AUTO_FIT_HARD_CAP_MS)) {
    fail("toast.held");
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
  return {
    toast: raw.toast === null ? null : parseAutoFitToastSnapshot(raw.toast),
  };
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
