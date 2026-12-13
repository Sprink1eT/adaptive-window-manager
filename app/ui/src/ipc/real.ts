// 真实适配器：直调 Tauri 的 invoke/listen，结果过校验器才交给业务层。
// 脏形状在这一层被拦成 invalid_argument，不把猜测留给组件。

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

import type { IpcClient, Unsubscribe } from "./client";
import { CONTRACT_VERSION, IPC_EVENTS } from "./types";
import type {
  GetSettingsResponse,
  HandshakeRequest,
  HandshakeResponse,
  IpcError,
  ListHotkeyBindingsResponse,
  ListWindowsResponse,
  OperationFinishedEvent,
  OperationProgressEvent,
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
  invalidResponseError,
  isContractCompatible,
  parseGetSettingsResponse,
  parseHandshakeResponse,
  parseListHotkeyBindingsResponse,
  parseListWindowsResponse,
  parseOperationFinishedEvent,
  parseOperationProgressEvent,
  parseSetHotkeyBindingsResponse,
  parseSetSettingsResponse,
  parseUndoLastResponse,
  parseUndoState,
  parseUndoStateChangedEvent,
  parseWindowsChangedEvent,
  toIpcError,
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

/** 订阅一个事件：负载过校验器才回调，握手失败或形状脏时不回调。 */
async function subscribe<T>(
  eventName: string,
  parse: (value: unknown) => T,
  handler: (event: T) => void,
): Promise<Unsubscribe> {
  const unlisten = await listen(eventName, (event) => {
    let parsed: T;
    try {
      parsed = parse(event.payload);
    } catch {
      // 事件的版本或形状不合契约：丢弃这一条，不让脏数据污染业务状态。
      return;
    }
    handler(parsed);
  });
  return () => {
    unlisten();
  };
}

export class TauriIpcClient implements IpcClient {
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
    return subscribe(IPC_EVENTS.windowsChanged, parseWindowsChangedEvent, handler);
  }

  onUndoStateChanged(
    handler: (event: UndoStateChangedEvent) => void,
  ): Promise<Unsubscribe> {
    return subscribe(
      IPC_EVENTS.undoStateChanged,
      parseUndoStateChangedEvent,
      handler,
    );
  }

  onOperationProgress(
    handler: (event: OperationProgressEvent) => void,
  ): Promise<Unsubscribe> {
    return subscribe(
      IPC_EVENTS.operationProgress,
      parseOperationProgressEvent,
      handler,
    );
  }

  onOperationFinished(
    handler: (event: OperationFinishedEvent) => void,
  ): Promise<Unsubscribe> {
    return subscribe(
      IPC_EVENTS.operationFinished,
      parseOperationFinishedEvent,
      handler,
    );
  }
}
