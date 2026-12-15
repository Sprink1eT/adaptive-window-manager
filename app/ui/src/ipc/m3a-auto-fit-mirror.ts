// M3a 契约测试镜像（仅供 *.test.ts 导入，不被任何生产适配器引用）：
// 形状校验器、线缆类型与共享样例加载。与 Rust 侧 m3a_contract_fixture/shapes.rs
// 逐字段对应；真实运行时（命令注册、权限、提示窗、不激活保证）不在此声明范围。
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
import { parseUndoState } from "./validate";
import { isContractCompatible } from "./validate";
import type { UndoState } from "./types";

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

export const AUTO_FIT_TOAST_PHASES = [
  "shown",
  "consumed",
  "expired",
  "superseded",
  "undo_failed",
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
] as const;

export type AutoFitToastPhase = (typeof AUTO_FIT_TOAST_PHASES)[number];
export type UndoAutoFitToastResult = (typeof UNDO_AUTO_FIT_TOAST_RESULTS)[number];

export interface AutoFitSnapshot {
  contractVersion: string;
  sessionId: string;
  switchEnabled: boolean;
  paused: boolean;
  effectiveEnabled: boolean;
  stateVersion: number;
  changedAtMs: number;
}

export interface AutoFitToastSnapshot {
  contractVersion: string;
  sessionId: string;
  toastId: string;
  toastSeq: number;
  undoToken: string;
  revision: number;
  phase: AutoFitToastPhase;
  issuedAtMs: number;
  expiresAtMs: number;
  affectedCount: number;
  changedAtMs: number;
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
  undoState: UndoState;
}

export interface GetAutoFitStateResponse {
  autoFitState: AutoFitSnapshot;
}

export interface GetAutoFitToastStateResponse {
  toast: AutoFitToastSnapshot | null;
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

function assertNoForbiddenInResponse(value: unknown, field: string): void {
  const raw = recordOf(value, field);
  for (const [key, item] of Object.entries(raw)) {
    // undoState 子对象沿用 v1 UndoState 校验器（其 lastFailure.windowId 是合法字段），
    // 禁用字段检查只覆盖顶层与其余子树，避免误伤既有合法形状。
    if (key === "undoState") {
      continue;
    }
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

export function parseAutoFitToastSnapshot(value: unknown): AutoFitToastSnapshot {
  assertNoForbiddenKeys(value, "toast");
  const raw = recordOf(value, "toast");
  const issuedAtMs = uIntOf(raw.issuedAtMs, "toast.issuedAtMs");
  const expiresAtMs = uIntOf(raw.expiresAtMs, "toast.expiresAtMs");
  if (expiresAtMs <= issuedAtMs) {
    fail("toast.expiresAtMs");
  }
  return {
    contractVersion: eventVersion(raw.contractVersion),
    sessionId: nonEmpty(raw.sessionId, "toast.sessionId"),
    toastId: nonEmpty(raw.toastId, "toast.toastId"),
    toastSeq: positive(raw.toastSeq, "toast.toastSeq"),
    undoToken: nonEmpty(raw.undoToken, "toast.undoToken"),
    revision: positive(raw.revision, "toast.revision"),
    phase: enumOf(raw.phase, "toast.phase", AUTO_FIT_TOAST_PHASES),
    issuedAtMs,
    expiresAtMs,
    affectedCount: positive(raw.affectedCount, "toast.affectedCount"),
    changedAtMs: uIntOf(raw.changedAtMs, "toast.changedAtMs"),
  };
}

/** M3a 空请求（get_*）：只拒绝禁用隐私字段，其余未知字段按 v1 加法规则忽略。 */
export function parseM3aEmptyRequest(value: unknown): Record<string, never> {
  assertNoForbiddenKeys(value, "request");
  recordOf(value, "request");
  return {};
}

export function parseUndoAutoFitToastRequest(value: unknown): UndoAutoFitToastRequest {
  assertNoForbiddenKeys(value, "request");
  const raw = recordOf(value, "request");
  return {
    sessionId: nonEmpty(raw.sessionId, "request.sessionId"),
    toastId: nonEmpty(raw.toastId, "request.toastId"),
    undoToken: nonEmpty(raw.undoToken, "request.undoToken"),
    expectedRevision: positive(raw.expectedRevision, "request.expectedRevision"),
  };
}

export function parseGetAutoFitStateResponse(value: unknown): GetAutoFitStateResponse {
  assertNoForbiddenInResponse(value, "response");
  const raw = recordOf(value, "response");
  return { autoFitState: parseAutoFitSnapshot(raw.autoFitState) };
}

export function parseGetAutoFitToastStateResponse(value: unknown): GetAutoFitToastStateResponse {
  assertNoForbiddenInResponse(value, "response");
  const raw = recordOf(value, "response");
  return {
    toast: raw.toast === null ? null : parseAutoFitToastSnapshot(raw.toast),
  };
}

function validateUndoResponse(response: UndoAutoFitToastResponse): void {
  const { result, toast, undoState } = response;
  if (result === "stale_state") {
    return;
  }
  if (toast === null) {
    fail("response.toast");
  }
  if (result === "undone") {
    if (toast.phase !== "consumed" || undoState.phase !== "idle") {
      fail("response.result");
    }
  } else if (result === "undo_failed_retry_required") {
    if (toast.phase !== "undo_failed" || undoState.phase !== "retry_required") {
      fail("response.result");
    }
  } else if (result === "already_consumed") {
    if (toast.phase !== "consumed" && toast.phase !== "undo_failed") {
      fail("response.toast.phase");
    }
  } else if (result === "expired") {
    if (toast.phase !== "expired") {
      fail("response.toast.phase");
    }
  } else if (result === "superseded") {
    if (toast.phase !== "superseded") {
      fail("response.toast.phase");
    }
  } else if (toast.phase !== "shown" || undoState.phase === "idle") {
    fail("response.result");
  }
}

export function parseUndoAutoFitToastResponse(value: unknown): UndoAutoFitToastResponse {
  assertNoForbiddenInResponse(value, "response");
  const raw = recordOf(value, "response");
  const response: UndoAutoFitToastResponse = {
    result: enumOf(raw.result, "response.result", UNDO_AUTO_FIT_TOAST_RESULTS),
    toast: raw.toast === null ? null : parseAutoFitToastSnapshot(raw.toast),
    undoState: parseUndoState(raw.undoState, "response.undoState"),
  };
  validateUndoResponse(response);
  return response;
}
