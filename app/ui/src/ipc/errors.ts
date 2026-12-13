// 错误载荷解析：IpcError 联合与热键动作/错误码的线缆校验。
// 从 validate.ts 拆出以控制单文件长度；只依赖 primitives 与 types。

import {
  enumOf,
  fail,
  recordOf,
  stableCodeOf,
  stringOf,
} from "./primitives";
import { HOTKEY_ACTIONS, HOTKEY_ERROR_CODES } from "./types";
import type {
  HotkeyAction,
  HotkeyDuplicateGroup,
  HotkeyErrorCode,
  HotkeyReservedHit,
  IpcError,
} from "./types";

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
      return {
        code,
        message,
        reasonCode: stableCodeOf(raw.reasonCode, "error.reasonCode"),
      };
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

/** 响应校验失败时给适配器用的契约错误，现场不保留原始脏形状。 */
export function invalidResponseError(): IpcError {
  return {
    code: "invalid_argument",
    message: "请求不合契约",
    field: "response",
    reason: "contract_validation_failed",
  };
}

/** 请求校验失败（调用方传入的形状不合契约）时用的错误，与响应侧分开。 */
export function invalidRequestError(): IpcError {
  return {
    code: "invalid_argument",
    message: "请求不合契约",
    field: "request",
    reason: "contract_validation_failed",
  };
}
