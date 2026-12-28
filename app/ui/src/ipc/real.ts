// 真实适配器：直调 Tauri 的 invoke/listen，结果过校验器才交给业务层。
// 脏形状在这一层被拦成 invalid_argument，不把猜测留给组件。

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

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
  });
  return () => {
    unlisten();
  };
}

const trayModes = ["unavailable", "manual", "global", "listed", "disabled", "paused"] as const;
const pauseOutcomes = ["settled", "cancelled", "conflict", "unavailable"] as const;
export type PauseOutcome = typeof pauseOutcomes[number];
export type TrayMode = typeof trayModes[number];

export class TauriIpcClient implements IpcClient {
  private readonly violationHandlers = new Set<
    (violation: ContractViolation) => void
  >();

  private notifyViolation(violation: ContractViolation): void {
    for (const handler of this.violationHandlers) {
      try {
        handler(violation);
      } catch {
        // 单个订阅者抛错不能中断其余订阅者与 Tauri 事件回调。
      }
    }
  }

  async onContractViolation(
    handler: (violation: ContractViolation) => void,
  ): Promise<Unsubscribe> {
    this.violationHandlers.add(handler);
    return () => {
      this.violationHandlers.delete(handler);
    };
  }
  readTrayMode(): Promise<TrayMode> {
    return call("get_smart_tray_state", {}, (value) => {
      const status = recordOf(value, "response");
      if (Object.keys(status).length !== 1) fail("response");
      return enumOf(status.mode, "response.mode", trayModes);
    });
  }

  setTrayPaused(paused: boolean): Promise<PauseOutcome> {
    return call("set_smart_tray_paused", { paused }, (value) => {
      const result = recordOf(value, "response");
      if (Object.keys(result).length !== 1) fail("response");
      return enumOf(result.outcome, "response.outcome", pauseOutcomes);
    });
  }

  async watchTrayMode(refresh: () => void, invalid: () => void): Promise<Unsubscribe> {
    const eventName = "ipc://smart-tray-state-invalidated";
    return listen(eventName, ({ payload }) => {
      const version = payload && typeof payload === "object" && "contractVersion" in payload
        ? payload.contractVersion : undefined;
      if (version !== CONTRACT_VERSION || Object.keys(payload ?? {}).length !== 1) {
        invalid();
        this.notifyViolation({
          eventName, field: version === CONTRACT_VERSION ? "event" : "event.contractVersion",
          reasonCode: version === CONTRACT_VERSION ? "invalid_payload" : "incompatible_version",
        });
        return;
      }
      refresh();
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
