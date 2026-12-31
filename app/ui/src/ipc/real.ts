// 真实适配器：直调 Tauri 的 invoke/listen，结果过校验器才交给业务层。
// 脏形状在这一层被拦成 invalid_argument，不把猜测留给组件。

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

import { ContractEvents } from "./contract-events";
import type { IpcClient, Unsubscribe } from "./client";
import { invalidResponseError, toIpcError } from "./errors";
import { ContractViolationError, enumOf, fail, recordOf } from "./primitives";
import { CONTRACT_VERSION, IPC_EVENTS } from "./types";
import type {
  AbandonUndoResponse,
  ContractViolation,
  GetSettingsResponse,
  HandshakeRequest,
  HandshakeResponse,
  IpcError,
  ListHotkeyBindingsResponse,
  ListWindowsResponse,
  OperationFinishedEvent,
  OperationProgressEvent,
  RetryUndoResponse,
  SetHotkeyBindingsRequest,
  SetHotkeyBindingsResponse,
  SetSettingsRequest,
  SetSettingsResponse,
  UndoLastResponse,
  UndoState,
  UndoStateChangedEvent,
  WindowsChangedEvent,
} from "./types";
import {
  isContractCompatible,
  parseGetSettingsResponse,
  parseHandshakeResponse,
  parseListHotkeyBindingsResponse,
  parseListWindowsResponse,
  parseOperationFinishedEvent,
  parseAbandonUndoResponse,
  parseOperationProgressEvent,
  parseRetryUndoResponse,
  parseSetHotkeyBindingsResponse,
  parseSetSettingsResponse,
  parseUndoLastResponse,
  parseUndoState,
  parseUndoStateChangedEvent,
  parseWindowsChangedEvent,
} from "./validate";

/** 调一条命令：invoke 拒绝时把拒绝值收敛为契约错误，其余原样抛出。 */
async function call<T>(
  command: string,
  request: unknown,
  parse: (value: unknown) => T,
): Promise<T> {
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

/** 订阅一个事件：负载过校验器才回调；违规不静默丢弃，改经违规回调报告。 */
async function subscribe<T>(
  eventName: string,
  parse: (value: unknown) => T,
  handler: (event: T) => void,
  onViolation: (violation: ContractViolation) => void,
  options?: Parameters<typeof listen>[2],
): Promise<Unsubscribe> {
  const unlisten = await listen(eventName, (event) => {
    let parsed: T;
    try {
      parsed = parse(event.payload);
    } catch (error) {
      const field =
        error instanceof ContractViolationError ? error.field : "event";
      onViolation({
        eventName,
        field,
        reasonCode:
          field === "event.contractVersion"
            ? "incompatible_version"
            : "invalid_payload",
      });
      return;
    }
    handler(parsed);
  }, options);
  return () => {
    unlisten();
  };
}

const trayModes = ["unavailable", "manual", "global", "listed", "disabled", "paused"] as const;
const pauseOutcomes = ["settled", "cancelled", "conflict", "unavailable"] as const;
const exceptionOutcomes = ["skipped", "restored", "empty", "cancelled", "conflict", "unavailable"] as const;
const exclusionOutcomes = ["excluded", "restored", "empty", "cancelled", "conflict", "unavailable"] as const;
export type ExclusionOutcome = typeof exclusionOutcomes[number];
export type ExceptionOutcome = typeof exceptionOutcomes[number];
export type PauseOutcome = typeof pauseOutcomes[number];
export type TrayMode = typeof trayModes[number];

export type TrayPolicy = {
  mode: TrayMode;
  memory: "off" | "active" | "paused" | "unknown";
};

const exceptionOptions = ["add", "restore", "both", "none", "unavailable"] as const;
export type TrayExceptionActions = {
  temporary: typeof exceptionOptions[number] | "inactive";
  persistent: typeof exceptionOptions[number];
};

export type TrayKeys = [string | { disabled: true }, string, string];
export type TrayHotkeys = {
  active: TrayKeys | null;
  revision: number | null;
  problem?: "invalid" | "rejected" | "failed" | "restart_required" | "unavailable" | null;
};
export type HotkeyTarget = { bindings: TrayKeys; revision: number };
const hotkeyOutcomes = ["settled", "invalid", "rejected", "failed", "restart_required", "conflict", "unavailable"] as const;
export type HotkeyOutcome = typeof hotkeyOutcomes[number];

// 只接受服务实际发布的规范名称。输入别名、冲突和保留键由原生保存逻辑统一处理。
function canonicalKeys(value: unknown): value is TrayKeys {
  const key = /^(?:Ctrl\+Alt\+(?:Shift\+)?|(?:Ctrl|Alt)\+Shift\+)(?:[A-Z0-9,.;'=/-]|\[|\]|F(?:[1-9]|10|11))$/;
  if (!Array.isArray(value) || value.length !== 3 || new Set(value).size !== 3) return false;
  return Array.from(value).every((v, i) => {
    if (typeof v === "string") return key.test(v);
    if (i !== 0) return false;
    const flag = recordOf(v, "response.active[0]");
    return flag.disabled === true && Object.keys(flag).length === 1;
  });
}

function revisionNumber(value: unknown): value is number {
  return typeof value === "number" && Number.isInteger(value) && value >= 1 && value <= 0xffffffff;
}

const loginStates = ["off", "on", "blocked", "other", "unavailable"] as const;
export type TrayLogin =
  | { state: "on" | "off"; revision: number }
  | { state: "blocked" | "other" | "unavailable"; revision: null };
export type LoginTarget = { enabled: boolean; revision: number };

const groupStates = ["off", "starting", "on", "stopping", "conflict", "failed", "unavailable"] as const;
export type TrayGroups = { state: typeof groupStates[number]; revision: number | null };
export type GroupTarget = { enabled: boolean; revision: number };

const recentOutcomes = ["none", "unchanged", "adjusted", "unconfirmed", "restored", "unavailable"] as const;
const unchangedReasons = ["same_frame", "below_minimum"] as const;
export type TrayRecent = {
  outcome: typeof recentOutcomes[number];
  recheckOriginal: boolean;
  reason?: typeof unchangedReasons[number] | null;
};

function parseRecent(value: Record<string, unknown>): TrayRecent {
  const outcome = enumOf(value.outcome, "response.outcome", recentOutcomes);
  const recheckOriginal = value.recheckOriginal;
  if (typeof recheckOriginal !== "boolean" || (recheckOriginal && outcome !== "adjusted")) fail("response.recheckOriginal");
  return { outcome, recheckOriginal };
}

export class TauriIpcClient extends ContractEvents implements IpcClient {
  readTrayMode(): Promise<TrayMode> {
    return call("get_smart_tray_state", {}, (value) => {
      const status = recordOf(value, "response");
      if (Object.keys(status).length !== 1) fail("response");
      return enumOf(status.mode, "response.mode", trayModes);
    });
  }

  // 只有明确缺少命令时才允许降级。异常响应和断线不能被视为旧版本。
  private async optionalTray<T>(
    command: string, request: LoginTarget | GroupTarget | HotkeyTarget | Record<string, never> | null,
    parse: (value: Record<string, unknown>) => T, fields = request ? 1 : 2,
  ): Promise<T | null> {
    let raw: unknown;
    try {
      raw = await invoke(command, { request: request ?? {} });
    } catch (error) {
      const parsed = toIpcError(error);
      if (error === `Command ${command} not found`
        || (parsed.code === "not_implemented" && parsed.command === command)) return null;
      throw parsed;
    }
    try {
      const value = recordOf(raw, "response");
      if (Object.keys(value).length !== fields) fail("response");
      return parse(value);
    } catch {
      throw invalidResponseError();
    }
  }

  readTrayHotkeys(): Promise<TrayHotkeys | null> {
    return this.optionalTray("get_smart_tray_hotkeys_v2", null, ({ active, revision, problem }) => {
      if (active === null && revision === null) {
        return { active, revision, problem: enumOf(problem, "response.problem", ["restart_required", "unavailable"] as const) };
      }
      if (!revisionNumber(revision)) fail("response.revision");
      if (active === null) {
        return { active, revision, problem: enumOf(problem, "response.problem", ["invalid", "rejected", "failed"] as const) };
      }
      if (!canonicalKeys(active) || problem !== null) fail("response");
      return { active, revision, problem };
    }, 3);
  }

  setTrayHotkeys({ bindings, revision }: HotkeyTarget) {
    return this.optionalTray("set_smart_tray_hotkeys_v2", { bindings, revision }, value =>
      enumOf(value.outcome, "response.outcome", hotkeyOutcomes));
  }

  readTrayLogin(): Promise<TrayLogin | null> {
    return this.optionalTray("get_smart_tray_login", null, value => {
      const state = enumOf(value.state, "response.state", loginStates);
      const revision = value.revision;
      if (state === "on" || state === "off") {
        if (!revisionNumber(revision)) fail("response.revision");
        return { state, revision };
      }
      if (revision !== null) fail("response.revision");
      return { state, revision };
    });
  }

  async setTrayLogin(target: LoginTarget) {
    const request = recordOf(target, "request");
    const { enabled, revision } = request;
    if (Object.keys(request).length !== 2 || typeof enabled !== "boolean" || !revisionNumber(revision)) fail("request");
    return this.optionalTray("set_smart_tray_login", { enabled, revision }, value =>
      enumOf(value.outcome, "response.outcome", ["settled", "cancelled", "conflict", "unavailable"] as const));
  }

  readTrayGroups(): Promise<TrayGroups | null> {
    return this.optionalTray("get_smart_tray_groups", null, value => {
      const state = enumOf(value.state, "response.state", groupStates);
      const revision = value.revision;
      if (state === "unavailable") {
        if (revision !== null) fail("response.revision");
        return { state, revision: null };
      }
      if (!revisionNumber(revision)) {
        fail("response.revision");
      }
      return { state, revision };
    });
  }

  setTrayGroups({ enabled, revision }: GroupTarget) {
    return this.optionalTray("set_smart_tray_groups", { enabled, revision }, value =>
      enumOf(value.outcome, "response.outcome", ["accepted", "conflict", "unavailable"] as const));
  }

  openTrayRules() {
    return this.optionalTray("open_smart_tray_rules", {}, value =>
      enumOf(value.outcome, "response.outcome", [
        "disabled", "enabled", "removed", "session_only", "cancelled", "empty", "conflict", "unavailable",
      ] as const));
  }

  openTrayUndo() {
    return this.optionalTray("open_smart_tray_undo", {}, value =>
      enumOf(value.outcome, "response.outcome", ["accepted", "cancelled", "empty", "conflict", "unavailable"] as const));
  }

  async readTrayRecent(current = () => true): Promise<TrayRecent | null> {
    const detail = await this.optionalTray("get_smart_tray_recent_detail", null, value => {
      const record = parseRecent(value);
      const reason = value.reason === null ? null : enumOf(value.reason, "response.reason", unchangedReasons);
      if (reason !== null && record.outcome !== "unchanged") fail("response.reason");
      return { ...record, reason };
    }, 3);
    if (detail !== null || !current()) return detail;
    return this.optionalTray("get_smart_tray_recent", null, parseRecent);
  }

  readTrayPolicy(): Promise<TrayPolicy | null> {
    return this.optionalTray("get_smart_tray_policy", null, value => {
      const mode = enumOf(value.mode, "response.mode", trayModes);
      const memory = enumOf(value.memory, "response.memory", ["off", "active", "paused", "unknown"] as const);
      if ((memory === "unknown") !== (mode === "unavailable")
        || (memory === "active" && mode !== "global")
        || (memory === "paused" && mode !== "paused")) fail("response.memory");
      return { mode, memory };
    });
  }

  setTrayMemory(enabled: boolean): Promise<PauseOutcome> {
    return this.trayAction("set_smart_tray_memory", { enabled }, pauseOutcomes);
  }

  readTrayExceptionActions(): Promise<TrayExceptionActions | null> {
    return this.optionalTray("get_smart_tray_exception_actions", null, value => {
      const temporary = enumOf(value.temporary, "response.temporary", [...exceptionOptions, "inactive"] as const);
      const persistent = enumOf(value.persistent, "response.persistent", exceptionOptions);
      if ((temporary === "unavailable" && persistent !== "unavailable")
        || (temporary === "inactive" && (persistent === "add" || persistent === "both"))) fail("response.persistent");
      return { temporary, persistent };
    });
  }

  openTrayExclusions(): Promise<ExclusionOutcome> {
    return this.trayAction("open_smart_tray_exclusions", {}, exclusionOutcomes);
  }

  setTrayPaused(paused: boolean): Promise<PauseOutcome> {
    return this.trayAction("set_smart_tray_paused", { paused }, pauseOutcomes);
  }

  setTrayGlobal(enabled: boolean): Promise<PauseOutcome> {
    return this.trayAction("set_smart_tray_global", { enabled }, pauseOutcomes);
  }

  openTrayExceptions(): Promise<ExceptionOutcome> {
    return this.trayAction("open_smart_tray_exceptions", {}, exceptionOutcomes);
  }

  private trayAction<T extends string>(command: string, request: Record<string, boolean>, outcomes: readonly T[]): Promise<T> {
    return call(command, request, (value) => {
      const result = recordOf(value, "response");
      if (Object.keys(result).length !== 1) fail("response");
      return enumOf(result.outcome, "response.outcome", outcomes);
    });
  }

  async watchTrayMode(refresh: () => void, invalid: () => void): Promise<Unsubscribe> {
    const eventName = "ipc://smart-tray-state-invalidated";
    return subscribe(eventName, (payload) => {
      const event = recordOf(payload, "event");
      if (typeof event.contractVersion !== "string" || !isContractCompatible(event.contractVersion, CONTRACT_VERSION)) {
        fail("event.contractVersion");
      }
      if (Object.keys(event).length !== 1) fail("event");
    }, refresh, (violation) => {
      invalid();
      this.notifyViolation(violation);
    }, { target: { kind: "WebviewWindow", label: "main" } });
  }

  async handshake(request: HandshakeRequest): Promise<HandshakeResponse> {
    const response = await call("ipc_handshake", request, parseHandshakeResponse);
    if (!response.compatible || !isContractCompatible(response.contractVersion, CONTRACT_VERSION)) {
      const error: IpcError = {
        code: "incompatible_contract",
        message: "前后端契约版本不兼容",
        expected: CONTRACT_VERSION,
        actual: response.contractVersion,
      };
      throw error;
    }
    return response;
  }

  listWindows(): Promise<ListWindowsResponse> {
    return call("list_windows", {}, parseListWindowsResponse);
  }

  getUndoState(): Promise<UndoState> {
    return call("get_undo_state", {}, parseUndoState);
  }

  undoLast(): Promise<UndoLastResponse> {
    return call("undo_last", {}, parseUndoLastResponse);
  }

  retryUndo(): Promise<RetryUndoResponse> {
    return call("retry_undo", {}, parseRetryUndoResponse);
  }

  abandonUndo(): Promise<AbandonUndoResponse> {
    return call("abandon_undo", {}, parseAbandonUndoResponse);
  }

  listHotkeyBindings(): Promise<ListHotkeyBindingsResponse> {
    return call("list_hotkey_bindings", {}, parseListHotkeyBindingsResponse);
  }

  setHotkeyBindings(
    request: SetHotkeyBindingsRequest,
  ): Promise<SetHotkeyBindingsResponse> {
    return call("set_hotkey_bindings", request, parseSetHotkeyBindingsResponse);
  }

  getSettings(): Promise<GetSettingsResponse> {
    return call("get_settings", {}, parseGetSettingsResponse);
  }

  setSettings(request: SetSettingsRequest): Promise<SetSettingsResponse> {
    return call("set_settings", request, parseSetSettingsResponse);
  }

  onWindowsChanged(
    handler: (event: WindowsChangedEvent) => void,
  ): Promise<Unsubscribe> {
    return subscribe(
      IPC_EVENTS.windowsChanged,
      parseWindowsChangedEvent,
      handler,
      (violation) => this.notifyViolation(violation),
    );
  }

  onUndoStateChanged(
    handler: (event: UndoStateChangedEvent) => void,
  ): Promise<Unsubscribe> {
    return subscribe(
      IPC_EVENTS.undoStateChanged,
      parseUndoStateChangedEvent,
      handler,
      (violation) => this.notifyViolation(violation),
    );
  }

  onOperationProgress(
    handler: (event: OperationProgressEvent) => void,
  ): Promise<Unsubscribe> {
    return subscribe(
      IPC_EVENTS.operationProgress,
      parseOperationProgressEvent,
      handler,
      (violation) => this.notifyViolation(violation),
    );
  }

  onOperationFinished(
    handler: (event: OperationFinishedEvent) => void,
  ): Promise<Unsubscribe> {
    return subscribe(
      IPC_EVENTS.operationFinished,
      parseOperationFinishedEvent,
      handler,
      (violation) => this.notifyViolation(violation),
    );
  }
}
