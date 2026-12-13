import { readFileSync } from "node:fs";
import { dirname, join, sep } from "node:path";
import { describe, expect, it } from "vitest";

import {
  CONTRACT_VERSION,
  HOTKEY_ERROR_CODES,
  IPC_COMMAND_NAMES,
  IPC_EVENTS,
} from "./types";
import {
  isContractCompatible,
  parseEmptyRequest,
  parseGetSettingsResponse,
  parseHandshakeRequest,
  parseHandshakeResponse,
  parseIpcError,
  parseListHotkeyBindingsResponse,
  parseListWindowsResponse,
  parseOperationFinishedEvent,
  parseOperationProgressEvent,
  parseHotkeyErrorCode,
  parseSetHotkeyBindingsRequest,
  parseSetHotkeyBindingsResponse,
  parseSetSettingsRequest,
  parseSetSettingsResponse,
  parseUndoLastResponse,
  parseUndoState,
  parseUndoStateChangedEvent,
  parseWindowInfo,
  parseWindowsChangedEvent,
} from "./validate";

// 工程测试约定：npm test 在 app/ 下执行，cwd 落在 ui/ 时取其父目录（见 config.test.ts）。
function fixturePath(): string {
  const cwd = process.cwd();
  const appDir = cwd.endsWith(`${sep}ui`) ? dirname(cwd) : cwd;
  return join(appDir, "ui", "src", "ipc", "fixtures", "contract-v1.json");
}

interface ContractFixture {
  contract_version: string;
  version_compatibility: Array<{
    requested: string;
    available: string;
    compatible: boolean;
  }>;
  commands: Record<string, { request: unknown; response: unknown }>;
  command_variants: Record<string, Record<string, unknown>>;
  hotkey_error_codes: string[];
  events: Record<string, unknown>;
  errors: unknown[];
  invalid_samples: Array<{ name: string; window: unknown }>;
}

const fixture = JSON.parse(readFileSync(fixturePath(), "utf8")) as ContractFixture;

describe("共享样例与前端契约类型", () => {
  it("样例契约版本与前端常量一致", () => {
    expect(fixture.contract_version).toBe(CONTRACT_VERSION);
  });

  it("样例命令集与契约命令集完全一致", () => {
    expect(Object.keys(fixture.commands).sort()).toEqual(
      [...IPC_COMMAND_NAMES].sort(),
    );
  });

  it("每个命令的请求与响应都逐字段合契约", () => {
    const handshake = fixture.commands.ipc_handshake;
    expect(parseHandshakeRequest(handshake.request)).toEqual(handshake.request);
    expect(parseHandshakeResponse(handshake.response)).toEqual(handshake.response);

    const listWindows = fixture.commands.list_windows;
    expect(parseEmptyRequest(listWindows.request)).toEqual(listWindows.request);
    expect(parseListWindowsResponse(listWindows.response)).toEqual(
      listWindows.response,
    );

    const getUndo = fixture.commands.get_undo_state;
    expect(parseEmptyRequest(getUndo.request)).toEqual(getUndo.request);
    expect(parseUndoState(getUndo.response)).toEqual(getUndo.response);

    const undoLast = fixture.commands.undo_last;
    expect(parseEmptyRequest(undoLast.request)).toEqual(undoLast.request);
    expect(parseUndoLastResponse(undoLast.response)).toEqual(undoLast.response);

    const listHotkeys = fixture.commands.list_hotkey_bindings;
    expect(parseEmptyRequest(listHotkeys.request)).toEqual(listHotkeys.request);
    expect(parseListHotkeyBindingsResponse(listHotkeys.response)).toEqual(
      listHotkeys.response,
    );

    const setHotkey = fixture.commands.set_hotkey_bindings;
    expect(parseSetHotkeyBindingsRequest(setHotkey.request)).toEqual(
      setHotkey.request,
    );
    expect(parseSetHotkeyBindingsResponse(setHotkey.response)).toEqual(
      setHotkey.response,
    );
    // 回滚终态与 applied 共用同一响应形状，单独锁住。
    const rolledBack = fixture.command_variants.set_hotkey_bindings.rolled_back;
    expect(parseSetHotkeyBindingsResponse(rolledBack)).toEqual(rolledBack);

    const getSettings = fixture.commands.get_settings;
    expect(parseEmptyRequest(getSettings.request)).toEqual(getSettings.request);
    expect(parseGetSettingsResponse(getSettings.response)).toEqual(
      getSettings.response,
    );

    const setSettings = fixture.commands.set_settings;
    expect(parseSetSettingsRequest(setSettings.request)).toEqual(
      setSettings.request,
    );
    expect(parseSetSettingsResponse(setSettings.response)).toEqual(
      setSettings.response,
    );
  });

  it("每个事件负载都逐字段合契约", () => {
    expect(Object.keys(fixture.events).sort()).toEqual(
      Object.values(IPC_EVENTS).sort(),
    );
    expect(
      parseWindowsChangedEvent(fixture.events[IPC_EVENTS.windowsChanged]),
    ).toEqual(fixture.events[IPC_EVENTS.windowsChanged]);
    expect(
      parseUndoStateChangedEvent(fixture.events[IPC_EVENTS.undoStateChanged]),
    ).toEqual(fixture.events[IPC_EVENTS.undoStateChanged]);
    expect(
      parseOperationProgressEvent(fixture.events[IPC_EVENTS.operationProgress]),
    ).toEqual(fixture.events[IPC_EVENTS.operationProgress]);
    expect(
      parseOperationFinishedEvent(fixture.events[IPC_EVENTS.operationFinished]),
    ).toEqual(fixture.events[IPC_EVENTS.operationFinished]);
  });

  it("每种错误都合契约且集合完整", () => {
    const codes = fixture.errors.map((error) => {
      const parsed = parseIpcError(error);
      expect(parsed).toEqual(error);
      return parsed.code;
    });
    expect([...new Set(codes)].sort()).toEqual(
      [
        "busy",
        "hotkey_invalid_chord",
        "hotkey_target_duplicates",
        "hotkey_target_reserved",
        "incompatible_contract",
        "internal",
        "invalid_argument",
        "not_implemented",
        "undo_empty",
        "window_not_found",
      ].sort(),
    );
  });

  it("热键错误码清单与契约枚举一致", () => {
    expect(fixture.hotkey_error_codes).toEqual([...HOTKEY_ERROR_CODES]);
    for (const code of fixture.hotkey_error_codes) {
      expect(parseHotkeyErrorCode(code, "code")).toBe(code);
    }
    expect(() => parseHotkeyErrorCode("hotkey_conflict", "code")).toThrow();
  });

  it("不合契约的窗口样例被拒绝", () => {
    for (const sample of fixture.invalid_samples) {
      expect(() => parseWindowInfo(sample.window), sample.name).toThrow();
    }
  });

  it("版本兼容判定与样例用例集一致", () => {
    for (const item of fixture.version_compatibility) {
      expect(isContractCompatible(item.requested, item.available)).toBe(
        item.compatible,
      );
    }
  });
});
