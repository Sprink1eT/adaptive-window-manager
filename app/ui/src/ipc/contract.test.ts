import { readFileSync } from "node:fs";
import { dirname, join, sep } from "node:path";
import { describe, expect, it } from "vitest";

import { parseHotkeyErrorCode, parseIpcError } from "./errors";
import {
  CONTRACT_VERSION,
  HOTKEY_ACTIONS,
  HOTKEY_APPLY_OUTCOMES,
  HOTKEY_ERROR_CODES,
  IPC_COMMAND_NAMES,
  IPC_ERROR_CODES,
  IPC_EVENTS,
  MOTION_LEVELS,
  OPERATION_OUTCOMES,
  OPERATION_PHASES,
  UNDO_PHASES,
  WINDOW_BACKGROUNDS,
  WINDOW_STATES,
} from "./types";
import {
  isContractCompatible,
  parseAbandonUndoResponse,
  parseEmptyRequest,
  parseGetSettingsResponse,
  parseHandshakeRequest,
  parseHandshakeResponse,
  parseListHotkeyBindingsResponse,
  parseListWindowsResponse,
  parseOperationFinishedEvent,
  parseOperationProgressEvent,
  parseRetryUndoResponse,
  parseSetHotkeyBindingsRequest,
  parseSetHotkeyBindingsResponse,
  parseSetSettingsRequest,
  parseSetSettingsResponse,
  parseSettings,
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
  enums: Record<string, string[]>;
  events: Record<string, unknown>;
  errors: unknown[];
  invalid_samples: Array<{ name: string; kind: string; value: unknown }>;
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

    const retryUndo = fixture.commands.retry_undo;
    expect(parseEmptyRequest(retryUndo.request)).toEqual(retryUndo.request);
    expect(parseRetryUndoResponse(retryUndo.response)).toEqual(retryUndo.response);

    const abandonUndo = fixture.commands.abandon_undo;
    expect(parseEmptyRequest(abandonUndo.request)).toEqual(abandonUndo.request);
    expect(parseAbandonUndoResponse(abandonUndo.response)).toEqual(
      abandonUndo.response,
    );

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

  it("兼容无引导字段的旧响应，只接受三种选择", () => {
    const legacy = { windowBackground: "mica", motionLevel: "full" };
    expect(parseSettings(legacy)).toEqual(legacy);
    for (const autoFitOnboarding of fixture.enums.autoFitOnboarding) {
      const state = { ...legacy, autoFitOnboarding };
      expect(parseSettings(state)).toEqual(state);
    }
    for (const invalid of [null, true, "on"]) {
      expect(() => parseSettings({ ...legacy, autoFitOnboarding: invalid })).toThrow();
    }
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
    expect([...new Set(codes)].sort()).toEqual([...fixture.enums.errorCode].sort());
  });

  it("每个枚举的全部取值与样例 enums 清单一致", () => {
    // 常量表与样例逐项比：任一端在校验器里增删或改名一个取值即红。
    expect([...WINDOW_STATES]).toEqual(fixture.enums.windowState);
    expect([...UNDO_PHASES]).toEqual(fixture.enums.undoPhase);
    expect([...HOTKEY_ACTIONS]).toEqual(fixture.enums.hotkeyAction);
    expect([...HOTKEY_ERROR_CODES]).toEqual(fixture.enums.hotkeyErrorCode);
    expect([...WINDOW_BACKGROUNDS]).toEqual(fixture.enums.windowBackground);
    expect([...MOTION_LEVELS]).toEqual(fixture.enums.motionLevel);
    expect([...OPERATION_PHASES]).toEqual(fixture.enums.operationPhase);
    expect([...OPERATION_OUTCOMES]).toEqual(fixture.enums.operationOutcome);
    expect([...HOTKEY_APPLY_OUTCOMES]).toEqual(fixture.enums.hotkeyApplyOutcome);
    expect([...IPC_ERROR_CODES]).toEqual(fixture.enums.errorCode);
    for (const code of fixture.enums.hotkeyErrorCode) {
      expect(parseHotkeyErrorCode(code, "code")).toBe(code);
    }
    expect(() => parseHotkeyErrorCode("hotkey_conflict", "code")).toThrow();
  });

  it("不合契约样例按 kind 被拒绝", () => {
    const parsers: Record<string, (value: unknown) => unknown> = {
      window: (value) => parseWindowInfo(value),
      undoState: (value) => parseUndoState(value),
      operationProgress: (value) => parseOperationProgressEvent(value),
      operationFinished: (value) => parseOperationFinishedEvent(value),
      setHotkeyBindingsResponse: (value) =>
        parseSetHotkeyBindingsResponse(value),
    };
    for (const sample of fixture.invalid_samples) {
      const parse = parsers[sample.kind];
      expect(parse, sample.name).toBeTruthy();
      expect(() => parse?.(sample.value), sample.name).toThrow();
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
