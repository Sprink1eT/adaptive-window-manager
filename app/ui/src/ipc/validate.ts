// 运行时校验器：把线缆上的未知形状逐字段重组为契约类型。
// 逐字段重组（而不是断言原对象）保证 TS 类型字段与线缆字段同名；
// 条件必填与稳定码格式等不变量与 Rust validate 同源，一并在此强制。

import { parseHotkeyAction, parseIpcError } from "./errors";
import {
  boolOf,
  enumOf,
  fail,
  intOf,
  recordOf,
  stableCodeOf,
  stringOf,
  optStringOf,
  uIntOf,
  U32_MAX,
} from "./primitives";
import {
  CONTRACT_VERSION,
  HOTKEY_APPLY_OUTCOMES,
  MOTION_LEVELS,
  OPERATION_OUTCOMES,
  OPERATION_PHASES,
  UNDO_PHASES,
  WINDOW_BACKGROUNDS,
  WINDOW_STATES,
} from "./types";
import type {
  AbandonUndoResponse,
  GetSettingsResponse,
  HandshakeRequest,
  HandshakeResponse,
  HotkeyBinding,
  ListHotkeyBindingsResponse,
  ListWindowsResponse,
  OperationFinishedEvent,
  OperationProgressEvent,
  Rect,
  RetryUndoResponse,
  SetHotkeyBindingsRequest,
  SetHotkeyBindingsResponse,
  SetSettingsRequest,
  SetSettingsResponse,
  Settings,
  UndoLastResponse,
  UndoState,
  UndoStateChangedEvent,
  WindowInfo,
  WindowsChangedEvent,
} from "./types";

export { parseIpcError } from "./errors";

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
  const x = intOf(raw.x, `${field}.x`);
  const y = intOf(raw.y, `${field}.y`);
  // Rust 侧 x/y 是 i32，越界值在 TS 侧同样拒绝，避免两端判定不一致。
  if (x < -2147483648 || x > 2147483647) {
    fail(`${field}.x`);
  }
  if (y < -2147483648 || y > 2147483647) {
    fail(`${field}.y`);
  }
  const rect: Rect = {
    x,
    y,
    width: uIntOf(raw.width, `${field}.width`, U32_MAX),
    height: uIntOf(raw.height, `${field}.height`, U32_MAX),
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
  const dpi = uIntOf(raw.dpi, `${field}.dpi`, U32_MAX);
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
            reasonCode: stableCodeOf(
              item.reasonCode,
              `${field}.lastFailure.reasonCode`,
            ),
          };
        })();
  const state: UndoState = {
    canUndo: boolOf(raw.canUndo, `${field}.canUndo`),
    phase: enumOf(raw.phase, `${field}.phase`, UNDO_PHASES),
    historyDepth: uIntOf(raw.historyDepth, `${field}.historyDepth`, U32_MAX),
    activeItemCount: uIntOf(
      raw.activeItemCount,
      `${field}.activeItemCount`,
      U32_MAX,
    ),
    failedCount: uIntOf(raw.failedCount, `${field}.failedCount`, U32_MAX),
    lastFailure: failure,
  };
  // 相位不变量（与 Rust UndoState::validate 同源）。
  const inRetry = state.phase === "retry_required";
  if (inRetry !== (state.failedCount > 0)) {
    fail(`${field}.failedCount`);
  }
  if (inRetry !== (state.lastFailure !== null)) {
    fail(`${field}.lastFailure`);
  }
  if ((state.phase === "idle" || inRetry) && state.activeItemCount !== 0) {
    fail(`${field}.activeItemCount`);
  }
  if (state.canUndo && (state.phase !== "idle" || state.historyDepth === 0)) {
    fail(`${field}.canUndo`);
  }
  return state;
}

export function parseHotkeyBinding(value: unknown, field = "binding"): HotkeyBinding {
  const raw = recordOf(value, field);
  return {
    action: parseHotkeyAction(raw.action, `${field}.action`),
    chord: optStringOf(raw.chord, `${field}.chord`),
  };
}

export function parseSettings(value: unknown, field = "settings"): Settings {
  const raw = recordOf(value, field);
  const settings: Settings = {
    windowBackground: enumOf(
      raw.windowBackground,
      `${field}.windowBackground`,
      WINDOW_BACKGROUNDS,
    ),
    motionLevel: enumOf(raw.motionLevel, `${field}.motionLevel`, MOTION_LEVELS),
  };
  if (raw.autoFitOnboarding !== undefined) {
    settings.autoFitOnboarding = enumOf(
      raw.autoFitOnboarding,
      `${field}.autoFitOnboarding`,
      ["unseen", "kept_off", "enabled"] as const,
    );
  }
  return settings;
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
    capturedAtMs: uIntOf(raw.capturedAtMs, "response.capturedAtMs"),
  };
}

export function parseUndoLastResponse(value: unknown): UndoLastResponse {
  const raw = recordOf(value, "response");
  return { undoState: parseUndoState(raw.undoState, "response.undoState") };
}

export function parseRetryUndoResponse(value: unknown): RetryUndoResponse {
  const raw = recordOf(value, "response");
  return { undoState: parseUndoState(raw.undoState, "response.undoState") };
}

export function parseAbandonUndoResponse(value: unknown): AbandonUndoResponse {
  const raw = recordOf(value, "response");
  if (!Array.isArray(raw.abandonedWindowIds)) {
    fail("response.abandonedWindowIds");
  }
  return {
    undoState: parseUndoState(raw.undoState, "response.undoState"),
    abandonedWindowIds: raw.abandonedWindowIds.map((item, index) =>
      stringOf(item, `response.abandonedWindowIds[${index}]`),
    ),
  };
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
  const bindings = raw.bindings.map((item, index) =>
    parseHotkeyBinding(item, `request.bindings[${index}]`),
  );
  const seen = new Set<string>();
  for (const binding of bindings) {
    if (seen.has(binding.action)) {
      fail("request.bindings");
    }
    seen.add(binding.action);
  }
  return { bindings };
}

export function parseSetHotkeyBindingsResponse(
  value: unknown,
): SetHotkeyBindingsResponse {
  const raw = recordOf(value, "response");
  if (!Array.isArray(raw.bindings)) {
    fail("response.bindings");
  }
  const response: SetHotkeyBindingsResponse = {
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
  const failedPresent =
    response.failedAction !== null && response.failedChord !== null;
  const failedAbsent =
    response.failedAction === null && response.failedChord === null;
  if (response.outcome === "applied" ? !failedAbsent : !failedPresent) {
    fail("response.failedAction");
  }
  return response;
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
    changedAtMs: uIntOf(raw.changedAtMs, "event.changedAtMs"),
  };
}

export function parseUndoStateChangedEvent(value: unknown): UndoStateChangedEvent {
  const raw = recordOf(value, "event");
  return {
    contractVersion: eventVersionOf(raw.contractVersion, "event.contractVersion"),
    undoState: parseUndoState(raw.undoState, "event.undoState"),
    changedAtMs: uIntOf(raw.changedAtMs, "event.changedAtMs"),
  };
}

export function parseOperationProgressEvent(value: unknown): OperationProgressEvent {
  const raw = recordOf(value, "event");
  return {
    contractVersion: eventVersionOf(raw.contractVersion, "event.contractVersion"),
    operationId: stringOf(raw.operationId, "event.operationId"),
    phase: enumOf(raw.phase, "event.phase", OPERATION_PHASES),
    detailCode:
      raw.detailCode === null
        ? null
        : stableCodeOf(raw.detailCode, "event.detailCode"),
    changedAtMs: uIntOf(raw.changedAtMs, "event.changedAtMs"),
  };
}

export function parseOperationFinishedEvent(value: unknown): OperationFinishedEvent {
  const raw = recordOf(value, "event");
  const event: OperationFinishedEvent = {
    contractVersion: eventVersionOf(raw.contractVersion, "event.contractVersion"),
    operationId: stringOf(raw.operationId, "event.operationId"),
    outcome: enumOf(raw.outcome, "event.outcome", OPERATION_OUTCOMES),
    error: raw.error === null ? null : parseIpcError(raw.error),
    changedAtMs: uIntOf(raw.changedAtMs, "event.changedAtMs"),
  };
  if ((event.outcome === "failed") !== (event.error !== null)) {
    fail("event.error");
  }
  return event;
}
