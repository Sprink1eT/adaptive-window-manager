// 运行时校验器：把线缆上的未知形状逐字段重组为契约类型。
// 校验失败抛 TypeError（字段路径进消息），适配器再转成 IpcError 抛给业务层。
// 逐字段重组（而不是断言原对象）保证 TS 类型字段与线缆字段同名，后续改名样例测试必红。

import { CONTRACT_VERSION, HOTKEY_ERROR_CODES } from "./types";
import type {
  GetSettingsResponse,
  HandshakeRequest,
  HandshakeResponse,
  HotkeyAction,
  HotkeyApplyOutcome,
  HotkeyBinding,
  HotkeyDuplicateGroup,
  HotkeyErrorCode,
  HotkeyReservedHit,
  IpcError,
  ListHotkeyBindingsResponse,
  ListWindowsResponse,
  MotionLevel,
  OperationFinishedEvent,
  OperationOutcome,
  OperationPhase,
  OperationProgressEvent,
  Rect,
  SetHotkeyBindingsRequest,
  SetHotkeyBindingsResponse,
  SetSettingsRequest,
  SetSettingsResponse,
  Settings,
  UndoLastResponse,
  UndoState,
  UndoStateChangedEvent,
  WindowBackground,
  WindowInfo,
  WindowState,
  WindowsChangedEvent,
} from "./types";

function fail(field: string): never {
  throw new TypeError(`契约字段 ${field} 不合规`);
}

function recordOf(value: unknown, field: string): Record<string, unknown> {
  if (typeof value !== "object" || value === null || Array.isArray(value)) {
    fail(field);
  }
  return value as Record<string, unknown>;
}

function stringOf(value: unknown, field: string): string {
  if (typeof value !== "string") {
    fail(field);
  }
  return value;
}

function optStringOf(value: unknown, field: string): string | null {
  if (value !== null && typeof value !== "string") {
    fail(field);
  }
  return value;
}

function intOf(value: unknown, field: string): number {
  if (typeof value !== "number" || !Number.isInteger(value)) {
    fail(field);
  }
  return value;
}

function boolOf(value: unknown, field: string): boolean {
  if (typeof value !== "boolean") {
    fail(field);
  }
  return value;
}

function enumOf<T extends string>(
  value: unknown,
  field: string,
  allowed: readonly T[],
): T {
  const text = stringOf(value, field);
  if (!(allowed as readonly string[]).includes(text)) {
    fail(field);
  }
  return text as T;
}

const WINDOW_STATES: readonly WindowState[] = ["normal", "minimized", "maximized"];
const UNDO_PHASES: readonly UndoState["phase"][] = [
  "idle",
  "pending",
  "restoring",
  "retry_required",
];
const HOTKEY_ACTIONS: readonly HotkeyAction[] = [
  "fit",
  "reprobe",
  "save",
  "undo",
  "cycle_stack",
  "cycle_stack_back",
  "arrange",
  "video_fit",
  "toggle_capsule",
  "open_settings",
];
const WINDOW_BACKGROUNDS: readonly WindowBackground[] = [
  "mica",
  "mica_alt",
  "acrylic",
  "solid",
];
const MOTION_LEVELS: readonly MotionLevel[] = ["off", "reduced", "full"];
const HOTKEY_APPLY_OUTCOMES: readonly HotkeyApplyOutcome[] = [
  "applied",
  "rolled_back",
  "rollback_failed",
];
const OPERATION_PHASES: readonly OperationPhase[] = ["started", "running", "finishing"];
const OPERATION_OUTCOMES: readonly OperationOutcome[] = [
  "succeeded",
  "failed",
  "cancelled",
];

/** 解析三段式版本，任一段不是整数或段数不对则返回 null。 */
export function parseContractVersion(version: string): [number, number, number] | null {
  const parts = version.split(".");
  if (parts.length !== 3) {
    return null;
  }
  const numbers: number[] = [];
  for (const part of parts) {
    // 只接受纯数字段，与 Rust 的 u32 解析行为对齐（前导零不单独拒绝）。
    if (!/^\d+$/.test(part)) {
      return null;
    }
    numbers.push(Number(part));
  }
  return [numbers[0], numbers[1], numbers[2]];
}

/** 兼容规则（与 Rust 同一纯函数）：主版本必须相等，次/补丁差异一律兼容。 */
export function isContractCompatible(requested: string, available: string): boolean {
  const req = parseContractVersion(requested);
  const avail = parseContractVersion(available);
  return req !== null && avail !== null && req[0] === avail[0];
}

function eventVersionOf(value: unknown, field: string): string {
  const version = stringOf(value, field);
  if (!isContractCompatible(version, CONTRACT_VERSION)) {
    fail(field);
  }
  return version;
}

export function parseRect(value: unknown, field = "rect"): Rect {
  const raw = recordOf(value, field);
  const rect: Rect = {
    x: intOf(raw.x, `${field}.x`),
    y: intOf(raw.y, `${field}.y`),
    width: intOf(raw.width, `${field}.width`),
    height: intOf(raw.height, `${field}.height`),
  };
  if (rect.width <= 0 || rect.height <= 0) {
    fail(field);
  }
  return rect;
}

export function parseWindowInfo(value: unknown, field = "window"): WindowInfo {
  const raw = recordOf(value, field);
  const bounds =
    raw.visibleBounds === null
      ? null
      : parseRect(raw.visibleBounds, `${field}.visibleBounds`);
  const isPrivate = boolOf(raw.isPrivate, `${field}.isPrivate`);
  const title = optStringOf(raw.title, `${field}.title`);
  // 隐私不变量与 Rust validate 同一条：隐私窗绝不带标题，整批拒收。
  if (isPrivate && title !== null) {
    fail(`${field}.title`);
  }
  const dpi = intOf(raw.dpi, `${field}.dpi`);
  if (dpi <= 0) {
    fail(`${field}.dpi`);
  }
  return {
    windowId: stringOf(raw.windowId, `${field}.windowId`),
    appId: stringOf(raw.appId, `${field}.appId`),
    appName: stringOf(raw.appName, `${field}.appName`),
    iconRef: optStringOf(raw.iconRef, `${field}.iconRef`),
    visibleBounds: bounds,
    monitorId: optStringOf(raw.monitorId, `${field}.monitorId`),
    dpi,
    windowState: enumOf(raw.windowState, `${field}.windowState`, WINDOW_STATES),
    isPrivate,
    title,
  };
}

export function parseUndoState(value: unknown, field = "undoState"): UndoState {
  const raw = recordOf(value, field);
  const failure =
    raw.lastFailure === null
      ? null
      : (() => {
          const item = recordOf(raw.lastFailure, `${field}.lastFailure`);
          return {
            windowId: stringOf(item.windowId, `${field}.lastFailure.windowId`),
            reasonCode: stringOf(item.reasonCode, `${field}.lastFailure.reasonCode`),
          };
        })();
  return {
    canUndo: boolOf(raw.canUndo, `${field}.canUndo`),
    phase: enumOf(raw.phase, `${field}.phase`, UNDO_PHASES),
    historyDepth: intOf(raw.historyDepth, `${field}.historyDepth`),
    activeItemCount: intOf(raw.activeItemCount, `${field}.activeItemCount`),
    lastFailure: failure,
  };
}

export function parseHotkeyAction(value: unknown, field: string): HotkeyAction {
  return enumOf(value, field, HOTKEY_ACTIONS);
}

export function parseHotkeyErrorCode(value: unknown, field: string): HotkeyErrorCode {
  return enumOf(value, field, HOTKEY_ERROR_CODES);
}

function parseDuplicateGroup(value: unknown, field: string): HotkeyDuplicateGroup {
  const raw = recordOf(value, field);
  if (!Array.isArray(raw.actions)) {
    fail(`${field}.actions`);
  }
  return {
    chord: stringOf(raw.chord, `${field}.chord`),
    actions: raw.actions.map((item, index) =>
      parseHotkeyAction(item, `${field}.actions[${index}]`),
    ),
  };
}

function parseReservedHit(value: unknown, field: string): HotkeyReservedHit {
  const raw = recordOf(value, field);
  return {
    action: parseHotkeyAction(raw.action, `${field}.action`),
    chord: stringOf(raw.chord, `${field}.chord`),
  };
}

export function parseHotkeyBinding(value: unknown, field = "binding"): HotkeyBinding {
  const raw = recordOf(value, field);
  return {
    action: parseHotkeyAction(raw.action, `${field}.action`),
    chord: optStringOf(raw.chord, `${field}.chord`),
    enabled: boolOf(raw.enabled, `${field}.enabled`),
  };
}

export function parseSettings(value: unknown, field = "settings"): Settings {
  const raw = recordOf(value, field);
  return {
    windowBackground: enumOf(
      raw.windowBackground,
      `${field}.windowBackground`,
      WINDOW_BACKGROUNDS,
    ),
    motionLevel: enumOf(raw.motionLevel, `${field}.motionLevel`, MOTION_LEVELS),
  };
}

export function parseHandshakeRequest(value: unknown): HandshakeRequest {
  const raw = recordOf(value, "request");
  return {
    requestedContractVersion: stringOf(
      raw.requestedContractVersion,
      "request.requestedContractVersion",
    ),
  };
}

export function parseHandshakeResponse(value: unknown): HandshakeResponse {
  const raw = recordOf(value, "response");
  return {
    contractVersion: stringOf(raw.contractVersion, "response.contractVersion"),
    compatible: boolOf(raw.compatible, "response.compatible"),
  };
}

export function parseEmptyRequest(value: unknown): Record<string, never> {
  recordOf(value, "request");
  return {};
}

export function parseListWindowsResponse(value: unknown): ListWindowsResponse {
  const raw = recordOf(value, "response");
  if (!Array.isArray(raw.windows)) {
    fail("response.windows");
  }
  return {
    windows: raw.windows.map((item, index) =>
      parseWindowInfo(item, `response.windows[${index}]`),
    ),
    capturedAtMs: intOf(raw.capturedAtMs, "response.capturedAtMs"),
  };
}

export function parseUndoLastResponse(value: unknown): UndoLastResponse {
  const raw = recordOf(value, "response");
  return { undoState: parseUndoState(raw.undoState, "response.undoState") };
}

export function parseListHotkeyBindingsResponse(
  value: unknown,
): ListHotkeyBindingsResponse {
  const raw = recordOf(value, "response");
  if (!Array.isArray(raw.bindings)) {
    fail("response.bindings");
  }
  return {
    bindings: raw.bindings.map((item, index) =>
      parseHotkeyBinding(item, `response.bindings[${index}]`),
    ),
  };
}

export function parseSetHotkeyBindingsRequest(
  value: unknown,
): SetHotkeyBindingsRequest {
  const raw = recordOf(value, "request");
  if (!Array.isArray(raw.bindings)) {
    fail("request.bindings");
  }
  return {
    bindings: raw.bindings.map((item, index) =>
      parseHotkeyBinding(item, `request.bindings[${index}]`),
    ),
  };
}

export function parseSetHotkeyBindingsResponse(
  value: unknown,
): SetHotkeyBindingsResponse {
  const raw = recordOf(value, "response");
  if (!Array.isArray(raw.bindings)) {
    fail("response.bindings");
  }
  return {
    outcome: enumOf(raw.outcome, "response.outcome", HOTKEY_APPLY_OUTCOMES),
    bindings: raw.bindings.map((item, index) =>
      parseHotkeyBinding(item, `response.bindings[${index}]`),
    ),
    failedAction:
      raw.failedAction === null
        ? null
        : parseHotkeyAction(raw.failedAction, "response.failedAction"),
    failedChord: optStringOf(raw.failedChord, "response.failedChord"),
  };
}

export function parseGetSettingsResponse(value: unknown): GetSettingsResponse {
  const raw = recordOf(value, "response");
  return { settings: parseSettings(raw.settings, "response.settings") };
}

export function parseSetSettingsRequest(value: unknown): SetSettingsRequest {
  const raw = recordOf(value, "request");
  return { settings: parseSettings(raw.settings, "request.settings") };
}

export function parseSetSettingsResponse(value: unknown): SetSettingsResponse {
  const raw = recordOf(value, "response");
  return { settings: parseSettings(raw.settings, "response.settings") };
}

export function parseWindowsChangedEvent(value: unknown): WindowsChangedEvent {
  const raw = recordOf(value, "event");
  if (!Array.isArray(raw.windows)) {
    fail("event.windows");
  }
  return {
    contractVersion: eventVersionOf(raw.contractVersion, "event.contractVersion"),
    windows: raw.windows.map((item, index) =>
      parseWindowInfo(item, `event.windows[${index}]`),
    ),
    changedAtMs: intOf(raw.changedAtMs, "event.changedAtMs"),
  };
}

export function parseUndoStateChangedEvent(value: unknown): UndoStateChangedEvent {
  const raw = recordOf(value, "event");
  return {
    contractVersion: eventVersionOf(raw.contractVersion, "event.contractVersion"),
    undoState: parseUndoState(raw.undoState, "event.undoState"),
    changedAtMs: intOf(raw.changedAtMs, "event.changedAtMs"),
  };
}

export function parseOperationProgressEvent(value: unknown): OperationProgressEvent {
  const raw = recordOf(value, "event");
  return {
    contractVersion: eventVersionOf(raw.contractVersion, "event.contractVersion"),
    operationId: stringOf(raw.operationId, "event.operationId"),
    phase: enumOf(raw.phase, "event.phase", OPERATION_PHASES),
    detailCode: optStringOf(raw.detailCode, "event.detailCode"),
    changedAtMs: intOf(raw.changedAtMs, "event.changedAtMs"),
  };
}

export function parseOperationFinishedEvent(value: unknown): OperationFinishedEvent {
  const raw = recordOf(value, "event");
  return {
    contractVersion: eventVersionOf(raw.contractVersion, "event.contractVersion"),
    operationId: stringOf(raw.operationId, "event.operationId"),
    outcome: enumOf(raw.outcome, "event.outcome", OPERATION_OUTCOMES),
    error: raw.error === null ? null : parseIpcError(raw.error),
    changedAtMs: intOf(raw.changedAtMs, "event.changedAtMs"),
  };
}

export function parseIpcError(value: unknown): IpcError {
  const raw = recordOf(value, "error");
  const code = stringOf(raw.code, "error.code");
  const message = stringOf(raw.message, "error.message");
  switch (code) {
    case "not_implemented":
      return { code, message, command: stringOf(raw.command, "error.command") };
    case "incompatible_contract":
      return {
        code,
        message,
        expected: stringOf(raw.expected, "error.expected"),
        actual: stringOf(raw.actual, "error.actual"),
      };
    case "invalid_argument":
      return {
        code,
        message,
        field: stringOf(raw.field, "error.field"),
        reason: stringOf(raw.reason, "error.reason"),
      };
    case "window_not_found":
      return { code, message, windowId: stringOf(raw.windowId, "error.windowId") };
    case "busy":
      return { code, message, reasonCode: stringOf(raw.reasonCode, "error.reasonCode") };
    case "undo_empty":
      return { code, message };
    case "hotkey_invalid_chord":
      return {
        code,
        message,
        action: parseHotkeyAction(raw.action, "error.action"),
        chord: stringOf(raw.chord, "error.chord"),
        reasonCode: parseHotkeyErrorCode(raw.reasonCode, "error.reasonCode"),
      };
    case "hotkey_target_duplicates": {
      if (!Array.isArray(raw.groups)) {
        fail("error.groups");
      }
      return {
        code,
        message,
        groups: raw.groups.map((item, index) =>
          parseDuplicateGroup(item, `error.groups[${index}]`),
        ),
      };
    }
    case "hotkey_target_reserved": {
      if (!Array.isArray(raw.hits)) {
        fail("error.hits");
      }
      return {
        code,
        message,
        hits: raw.hits.map((item, index) =>
          parseReservedHit(item, `error.hits[${index}]`),
        ),
      };
    }
    case "internal":
      return { code, message };
    default:
      return fail("error.code");
  }
}

/** 把 invoke 的拒绝值收敛为契约错误：形状对得上就原样用，否则归并为 internal。 */
export function toIpcError(value: unknown): IpcError {
  try {
    return parseIpcError(value);
  } catch {
    return { code: "internal", message: "内部错误" };
  }
}

/** 校验失败时给适配器用的契约错误，现场不保留原始脏形状。 */
export function invalidResponseError(): IpcError {
  return {
    code: "invalid_argument",
    message: "请求不合契约",
    field: "response",
    reason: "contract_validation_failed",
  };
}
