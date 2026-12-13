// 统一调用接口：业务层只依赖这一层，不直接碰 invoke/listen。
// 真实与模拟两个适配器都实现它，切换只换实现类（见 index.ts 的选择开关）。

import type {
  GetSettingsResponse,
  HandshakeRequest,
  HandshakeResponse,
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

/** 取消订阅函数：调用后不再收到该事件的推送。 */
export type Unsubscribe = () => void;

/** 适配器选择模式。 */
export type IpcMode = "real" | "mock";

export interface IpcClient {
  /**
   * 版本握手。兼容时返回结果；不兼容时抛 incompatible_contract，
   * 调用方据此停止业务调用，不降级猜字段。
   */
  handshake(request: HandshakeRequest): Promise<HandshakeResponse>;
  listWindows(): Promise<ListWindowsResponse>;
  getUndoState(): Promise<UndoState>;
  undoLast(): Promise<UndoLastResponse>;
  listHotkeyBindings(): Promise<ListHotkeyBindingsResponse>;
  /** 整表设置：校验拒绝抛 IpcError，注册失败回滚以响应 outcome 表达。 */
  setHotkeyBindings(
    request: SetHotkeyBindingsRequest,
  ): Promise<SetHotkeyBindingsResponse>;
  getSettings(): Promise<GetSettingsResponse>;
  setSettings(request: SetSettingsRequest): Promise<SetSettingsResponse>;
  onWindowsChanged(
    handler: (event: WindowsChangedEvent) => void,
  ): Promise<Unsubscribe>;
  onUndoStateChanged(
    handler: (event: UndoStateChangedEvent) => void,
  ): Promise<Unsubscribe>;
  onOperationProgress(
    handler: (event: OperationProgressEvent) => void,
  ): Promise<Unsubscribe>;
  onOperationFinished(
    handler: (event: OperationFinishedEvent) => void,
  ): Promise<Unsubscribe>;
}
