// 模拟适配器：前端在后端未接入时按同一契约开发的假数据实现。
// 默认数据与共享样例一致；可注入延迟、逐命令故障与手动事件推送。

import type { IpcClient, Unsubscribe } from "./client";
import { invalidRequestError } from "./errors";
import { CONTRACT_VERSION } from "./types";
import type {
  AbandonUndoResponse,
  ContractViolation,
  GetSettingsResponse,
  HandshakeRequest,
  HandshakeResponse,
  HotkeyAction,
  HotkeyBinding,
  HotkeyDuplicateGroup,
  HotkeyReservedHit,
  IpcCommandName,
  IpcError,
  ListHotkeyBindingsResponse,
  ListWindowsResponse,
  OperationFinishedEvent,
  OperationProgressEvent,
  RetryUndoResponse,
  Settings,
  SetHotkeyBindingsRequest,
  SetHotkeyBindingsResponse,
  SetSettingsRequest,
  SetSettingsResponse,
  UndoLastResponse,
  UndoState,
  UndoStateChangedEvent,
  WindowInfo,
  WindowsChangedEvent,
} from "./types";
import {
  isContractCompatible,
  parseOperationFinishedEvent,
  parseOperationProgressEvent,
  parseSetHotkeyBindingsRequest,
  parseSetSettingsRequest,
  parseUndoStateChangedEvent,
  parseWindowsChangedEvent,
} from "./validate";

/** 模拟时钟默认时刻，与样例文件的 capturedAtMs 一致，方便逐值对拍。 */
export const MOCK_NOW_MS = 1760000000000;

export interface MockIpcClientOptions {
  /** 每条命令的固定延迟（毫秒），默认 0。 */
  delayMs?: number;
  /** 逐命令故障注入：命中时该命令抛克隆后的错误。 */
  failures?: Partial<Record<IpcCommandName, IpcError>>;
  nowMs?: () => number;
  windows?: WindowInfo[];
  undoState?: UndoState;
  bindings?: HotkeyBinding[];
  settings?: Settings;
  /** 模拟注册失败：该动作的弦一旦变更即回滚，响应 outcome 为 rolled_back。 */
  registerFailureAction?: HotkeyAction;
}

function defaultWindows(): WindowInfo[] {
  return [
    {
      windowId: "win-0001",
      appId: "notepad.exe",
      appName: "记事本",
      iconRef: "icon-app-notepad",
      visibleBounds: { x: 100, y: 80, width: 800, height: 600 },
      monitorId: "mon-0",
      dpi: 144,
      windowState: "normal",
      isPrivate: false,
      title: "虚构标题.txt",
    },
    {
      windowId: "win-0002",
      appId: "wechat.exe",
      appName: "微信",
      iconRef: null,
      visibleBounds: null,
      monitorId: null,
      dpi: 96,
      windowState: "minimized",
      isPrivate: true,
      title: null,
    },
    {
      windowId: "win-0003",
      appId: "chrome.exe",
      appName: "浏览器",
      iconRef: "icon-app-chrome",
      visibleBounds: { x: 2560, y: 0, width: 2560, height: 1380 },
      monitorId: "mon-1",
      dpi: 96,
      windowState: "maximized",
      isPrivate: false,
      title: null,
    },
  ];
}

function defaultUndoState(): UndoState {
  return {
    canUndo: false,
    phase: "retry_required",
    historyDepth: 3,
    activeItemCount: 1,
    failedCount: 1,
    lastFailure: { windowId: "win-0001", reasonCode: "window_not_found" },
  };
}

function defaultBindings(): HotkeyBinding[] {
  const chords: Array<[HotkeyBinding["action"], string]> = [
    ["fit", "Ctrl+Alt+F"],
    ["reprobe", "Ctrl+Alt+Shift+F"],
    ["save", "Ctrl+Alt+S"],
    ["undo", "Ctrl+Alt+Z"],
    ["cycle_stack", "Ctrl+Alt+."],
    ["cycle_stack_back", "Ctrl+Alt+,"],
    ["arrange", "Ctrl+Alt+L"],
    ["video_fit", "Ctrl+Alt+V"],
    ["toggle_capsule", "Ctrl+Alt+E"],
    ["open_settings", "Ctrl+Alt+O"],
  ];
  return chords.map(([action, chord]) => ({ action, chord }));
}

// 纯数据克隆：契约类型只有 JSON 值，JSON 往返足够且不依赖特定运行时。
function clone<T>(value: T): T {
  return JSON.parse(JSON.stringify(value)) as T;
}

function toWireSettings(settings: Settings): Settings {
  const wire = clone(settings);
  if (wire.autoFitOnboarding === "unseen") {
    delete wire.autoFitOnboarding;
  }
  return wire;
}

export class MockIpcClient implements IpcClient {
  private readonly delayMs: number;
  private readonly failures: Partial<Record<IpcCommandName, IpcError>>;
  private readonly nowMs: () => number;
  private windows: WindowInfo[];
  private undoState: UndoState;
  private bindings: HotkeyBinding[];
  private settings: Settings;
  private readonly registerFailureAction?: HotkeyAction;
  private readonly windowsHandlers = new Set<(e: WindowsChangedEvent) => void>();
  private readonly undoHandlers = new Set<(e: UndoStateChangedEvent) => void>();
  private readonly progressHandlers = new Set<
    (e: OperationProgressEvent) => void
  >();
  private readonly finishedHandlers = new Set<
    (e: OperationFinishedEvent) => void
  >();
  private readonly violationHandlers = new Set<
    (v: ContractViolation) => void
  >();

  constructor(options: MockIpcClientOptions = {}) {
    this.delayMs = options.delayMs ?? 0;
    this.failures = options.failures ?? {};
    this.nowMs = options.nowMs ?? (() => MOCK_NOW_MS);
    this.windows = clone(options.windows ?? defaultWindows());
    this.undoState = clone(options.undoState ?? defaultUndoState());
    this.bindings = clone(options.bindings ?? defaultBindings());
    this.registerFailureAction = options.registerFailureAction;
    this.settings = clone(options.settings ?? {
      windowBackground: "mica",
      motionLevel: "full",
      autoFitOnboarding: "unseen",
    });
  }

  private async gate(command: IpcCommandName): Promise<void> {
    if (this.delayMs > 0) {
      await new Promise((resolve) => setTimeout(resolve, this.delayMs));
    }
    const failure = this.failures[command];
    if (failure) {
      throw clone(failure);
    }
  }

  async handshake(request: HandshakeRequest): Promise<HandshakeResponse> {
    await this.gate("ipc_handshake");
    const compatible = isContractCompatible(
      request.requestedContractVersion,
      CONTRACT_VERSION,
    );
    if (!compatible) {
      const error: IpcError = {
        code: "incompatible_contract",
        message: "前后端契约版本不兼容",
        expected: request.requestedContractVersion,
        actual: CONTRACT_VERSION,
      };
      throw error;
    }
    return { contractVersion: CONTRACT_VERSION, compatible: true };
  }

  async listWindows(): Promise<ListWindowsResponse> {
    await this.gate("list_windows");
    return { windows: clone(this.windows), capturedAtMs: this.nowMs() };
  }

  async getUndoState(): Promise<UndoState> {
    await this.gate("get_undo_state");
    return clone(this.undoState);
  }

  async undoLast(): Promise<UndoLastResponse> {
    await this.gate("undo_last");
    // 复刻 76 的拒绝语义：活跃组未决不许新开撤销，无历史不许空撤销。
    if (this.undoState.phase !== "idle") {
      const error: IpcError = {
        code: "busy",
        message: "有未完成的操作",
        reasonCode: "undo_in_progress",
      };
      throw error;
    }
    if (this.undoState.historyDepth <= 0 || !this.undoState.canUndo) {
      const error: IpcError = {
        code: "undo_empty",
        message: "没有可撤销的操作",
      };
      throw error;
    }
    this.undoState = {
      canUndo: false,
      phase: "restoring",
      historyDepth: this.undoState.historyDepth - 1,
      activeItemCount: 2,
      failedCount: 0,
      lastFailure: null,
    };
    return { undoState: clone(this.undoState) };
  }

  /** retry/abandon 的相位闸门：76 规定失败项必须经显式重试或整批放弃离开本轮。 */
  private requireRetryPhase(): UndoState {
    if (this.undoState.phase === "retry_required") {
      return this.undoState;
    }
    if (this.undoState.phase === "idle") {
      const error: IpcError = {
        code: "undo_empty",
        message: "没有可撤销的操作",
      };
      throw error;
    }
    const error: IpcError = {
      code: "busy",
      message: "有未完成的操作",
      reasonCode: "undo_in_progress",
    };
    throw error;
  }

  async retryUndo(): Promise<RetryUndoResponse> {
    await this.gate("retry_undo");
    const state = this.requireRetryPhase();
    this.undoState = {
      canUndo: false,
      phase: "restoring",
      historyDepth: state.historyDepth,
      activeItemCount: state.failedCount,
      failedCount: 0,
      lastFailure: null,
    };
    return { undoState: clone(this.undoState) };
  }

  async abandonUndo(): Promise<AbandonUndoResponse> {
    await this.gate("abandon_undo");
    const state = this.requireRetryPhase();
    const abandonedWindowIds = state.lastFailure
      ? [state.lastFailure.windowId]
      : [];
    this.undoState = {
      canUndo: state.historyDepth > 0,
      phase: "idle",
      historyDepth: state.historyDepth,
      activeItemCount: 0,
      failedCount: 0,
      lastFailure: null,
    };
    return {
      undoState: clone(this.undoState),
      abandonedWindowIds,
    };
  }

  async listHotkeyBindings(): Promise<ListHotkeyBindingsResponse> {
    await this.gate("list_hotkey_bindings");
    return { bindings: clone(this.bindings) };
  }

  async setHotkeyBindings(
    request: SetHotkeyBindingsRequest,
  ): Promise<SetHotkeyBindingsResponse> {
    await this.gate("set_hotkey_bindings");
    let target: HotkeyBinding[];
    try {
      target = parseSetHotkeyBindingsRequest(request).bindings;
    } catch {
      throw invalidRequestError();
    }
    // 整表校验（与 78 的 plan_rebind 同序：先重复、后保留）。
    // 模拟层不做规范化解析，按已回传的规范弦精确比较即可复刻拒绝语义。
    const byChord = new Map<string, HotkeyAction[]>();
    for (const binding of target) {
      if (binding.chord !== null) {
        const actions = byChord.get(binding.chord) ?? [];
        actions.push(binding.action);
        byChord.set(binding.chord, actions);
      }
    }
    const groups: HotkeyDuplicateGroup[] = [...byChord.entries()]
      .filter(([, actions]) => actions.length > 1)
      .map(([chord, actions]) => ({ chord, actions }));
    if (groups.length > 0) {
      const error: IpcError = {
        code: "hotkey_target_duplicates",
        message: "目标绑定表存在重复的快捷键",
        groups,
      };
      throw error;
    }
    const hits: HotkeyReservedHit[] = target
      .filter((binding) => binding.chord === "Win+L")
      .map((binding) => ({ action: binding.action, chord: "Win+L" }));
    if (hits.length > 0) {
      const error: IpcError = {
        code: "hotkey_target_reserved",
        message: "快捷键与系统保留组合冲突",
        hits,
      };
      throw error;
    }
    const failAction = this.registerFailureAction;
    if (failAction !== undefined) {
      const wanted = target.find((binding) => binding.action === failAction);
      const current = this.bindings.find(
        (binding) => binding.action === failAction,
      );
      if (wanted && wanted.chord !== null && wanted.chord !== current?.chord) {
        return {
          outcome: "rolled_back",
          bindings: clone(this.bindings),
          failedAction: failAction,
          failedChord: wanted.chord,
        };
      }
    }
    this.bindings = clone(target);
    return {
      outcome: "applied",
      bindings: clone(this.bindings),
      failedAction: null,
      failedChord: null,
    };
  }

  async getSettings(): Promise<GetSettingsResponse> {
    await this.gate("get_settings");
    return { settings: toWireSettings(this.settings) };
  }

  async setSettings(request: SetSettingsRequest): Promise<SetSettingsResponse> {
    await this.gate("set_settings");
    try {
      this.settings = clone(parseSetSettingsRequest(request).settings);
    } catch {
      throw invalidRequestError();
    }
    return { settings: toWireSettings(this.settings) };
  }

  async onWindowsChanged(
    handler: (event: WindowsChangedEvent) => void,
  ): Promise<Unsubscribe> {
    this.windowsHandlers.add(handler);
    return () => {
      this.windowsHandlers.delete(handler);
    };
  }

  async onUndoStateChanged(
    handler: (event: UndoStateChangedEvent) => void,
  ): Promise<Unsubscribe> {
    this.undoHandlers.add(handler);
    return () => {
      this.undoHandlers.delete(handler);
    };
  }

  async onOperationProgress(
    handler: (event: OperationProgressEvent) => void,
  ): Promise<Unsubscribe> {
    this.progressHandlers.add(handler);
    return () => {
      this.progressHandlers.delete(handler);
    };
  }

  async onOperationFinished(
    handler: (event: OperationFinishedEvent) => void,
  ): Promise<Unsubscribe> {
    this.finishedHandlers.add(handler);
    return () => {
      this.finishedHandlers.delete(handler);
    };
  }

  /**
   * 违规订阅：模拟层从不触发。它的 push 方法在入口用同一校验器校验，
   * 脏数据直接抛错给推送方（开发期编程错误），不会以事件形式漏过。
   */
  async onContractViolation(
    handler: (violation: ContractViolation) => void,
  ): Promise<Unsubscribe> {
    this.violationHandlers.add(handler);
    return () => {
      this.violationHandlers.delete(handler);
    };
  }

  /** 手动推送窗口快照，同时更新 mock 内部状态，让后续 listWindows 与之一致。 */
  pushWindowsChanged(windows: WindowInfo[] = this.windows): WindowsChangedEvent {
    this.windows = clone(windows);
    const event = parseWindowsChangedEvent({
      contractVersion: CONTRACT_VERSION,
      windows: clone(windows),
      changedAtMs: this.nowMs(),
    });
    for (const handler of this.windowsHandlers) {
      handler(clone(event));
    }
    return event;
  }

  pushUndoStateChanged(undoState: UndoState = this.undoState): UndoStateChangedEvent {
    this.undoState = clone(undoState);
    const event = parseUndoStateChangedEvent({
      contractVersion: CONTRACT_VERSION,
      undoState: clone(undoState),
      changedAtMs: this.nowMs(),
    });
    for (const handler of this.undoHandlers) {
      handler(clone(event));
    }
    return event;
  }

  pushOperationProgress(
    partial: Omit<OperationProgressEvent, "contractVersion" | "changedAtMs">,
  ): OperationProgressEvent {
    const event = parseOperationProgressEvent({
      contractVersion: CONTRACT_VERSION,
      ...partial,
      changedAtMs: this.nowMs(),
    });
    for (const handler of this.progressHandlers) {
      handler(clone(event));
    }
    return event;
  }

  pushOperationFinished(
    partial: Omit<OperationFinishedEvent, "contractVersion" | "changedAtMs">,
  ): OperationFinishedEvent {
    const event = parseOperationFinishedEvent({
      contractVersion: CONTRACT_VERSION,
      ...partial,
      changedAtMs: this.nowMs(),
    });
    for (const handler of this.finishedHandlers) {
      handler(clone(event));
    }
    return event;
  }
}
