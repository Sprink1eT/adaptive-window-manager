// 契约 v1 的前端类型：字段名以共享样例 fixtures/contract-v1.json 为真源。
// 约定与 Rust 侧一致：字段驼峰、枚举值蛇形、坐标一律物理像素。

/** 当前契约版本。Rust 常量、样例文件头三处必须一致，任一处改动样例测试都会失败。 */
export const CONTRACT_VERSION = "1.0.0";

/** 事件名常量。后端发射点在本任务尚未接线，名字先按契约冻结。 */
export const IPC_EVENTS = {
  windowsChanged: "ipc://windows-changed",
  undoStateChanged: "ipc://undo-state-changed",
  operationProgress: "ipc://operation-progress",
  operationFinished: "ipc://operation-finished",
} as const;

export type IpcEventName = (typeof IPC_EVENTS)[keyof typeof IPC_EVENTS];

/** 物理像素矩形。x/y 可为负（多显示器），width/height 必须为正。 */
export interface Rect {
  x: number;
  y: number;
  width: number;
  height: number;
}

export type WindowState = "normal" | "minimized" | "maximized";

/**
 * 展示给 UI 的窗口信息。
 * windowId 是后端生成的会话内不透明标识，不暴露裸 HWND：
 * 所有写操作必须回后端执行，前端拿不到句柄也就无法误动窗口。
 */
export interface WindowInfo {
  windowId: string;
  appId: string;
  appName: string;
  /** 不透明图标引用（后端图标缓存的键），不传字节与路径。 */
  iconRef: string | null;
  /** DWM 可见边框，物理像素；最小化时没有屏幕可见框，为 null。 */
  visibleBounds: Rect | null;
  monitorId: string | null;
  /** 显示器 DPI（物理口径，如 144），必须为正。 */
  dpi: number;
  windowState: WindowState;
  isPrivate: boolean;
  /** 标题。隐私窗口必须为 null，校验器强制这一条。 */
  title: string | null;
}

/** 撤销活跃组相位，对齐后端 76 状态机（待决组、恢复逐项确认、失败待重试）。 */
export type UndoPhase = "idle" | "pending" | "restoring" | "retry_required";

export interface UndoFailure {
  windowId: string;
  /** 后端稳定码，不含标题与内容。 */
  reasonCode: string;
}

export interface UndoState {
  /** 是否有可撤销的已提交组；非 idle 时必为 false（Busy 语义）。 */
  canUndo: boolean;
  phase: UndoPhase;
  /** 已提交组数（后端默认容量 20）。 */
  historyDepth: number;
  /** 活跃组未确认项数；idle 与 retry_required 时为 0。 */
  activeItemCount: number;
  /** 当前失败集项数；仅 retry_required 时大于 0。 */
  failedCount: number;
  /** 最近一项失败；仅 retry_required 时非 null。 */
  lastFailure: UndoFailure | null;
}

export interface RetryUndoResponse {
  undoState: UndoState;
}

export interface AbandonUndoResponse {
  undoState: UndoState;
  /** 交还的失败窗口标识。放弃不是成功，后端须逐窗记日志。 */
  abandonedWindowIds: string[];
}

/** 可绑定热键的动作，取值对齐旧版默认表与后端纯逻辑的接口形状。 */
export type HotkeyAction =
  | "fit"
  | "reprobe"
  | "save"
  | "undo"
  | "cycle_stack"
  | "cycle_stack_back"
  | "arrange"
  | "video_fit"
  | "toggle_capsule"
  | "open_settings";

export interface HotkeyBinding {
  action: HotkeyAction;
  /** 后端规范化的弦字符串，null 即未绑定（没有单独的启用概念）。 */
  chord: string | null;
}

/**
 * 热键解析失败的稳定错误码，与后端纯逻辑 HotkeyError 变体一一对应
 * （Empty、EmptyToken 等十项，顺序即码表顺序）。78 本身没有线缆码，
 * 码表在契约冻结，由样例 enums.hotkeyErrorCode 锁定两端。
 */
export type HotkeyErrorCode =
  | "empty"
  | "empty_token"
  | "duplicate_modifier"
  | "unsupported_key"
  | "multiple_primary_keys"
  | "missing_primary_key"
  | "missing_modifier"
  | "not_persistent"
  | "unknown_modifier_bits"
  | "unsupported_virtual_key";

/** 全部热键错误码，顺序与后端枚举声明一致。 */
export const HOTKEY_ERROR_CODES: readonly HotkeyErrorCode[] = [
  "empty",
  "empty_token",
  "duplicate_modifier",
  "unsupported_key",
  "multiple_primary_keys",
  "missing_primary_key",
  "missing_modifier",
  "not_persistent",
  "unknown_modifier_bits",
  "unsupported_virtual_key",
];

/** 目标表内部重复的一组：同一规范弦被多个动作占用。 */
export interface HotkeyDuplicateGroup {
  chord: string;
  actions: HotkeyAction[];
}

/** 命中的保留组合一条。保留组合不是动作，明细里刻意没有冲突动作字段。 */
export interface HotkeyReservedHit {
  action: HotkeyAction;
  chord: string;
}

/**
 * 整表设置的执行结果。校验拒绝走 IpcError；进入执行层后注册失败并回滚
 * 放在响应里，并附当场回读的绑定表。
 */
export type HotkeyApplyOutcome = "applied" | "rolled_back" | "rollback_failed";

/** 窗口背景材质四选一。 */
export type WindowBackground = "mica" | "mica_alt" | "acrylic" | "solid";

/** 动效档位。契约只传档位，时长与曲线归前端令牌，不在后端写死。 */
export type MotionLevel = "off" | "reduced" | "full";
export type AutoFitOnboarding = "unseen" | "kept_off" | "enabled";

export interface Settings {
  windowBackground: WindowBackground;
  motionLevel: MotionLevel;
  autoFitOnboarding?: AutoFitOnboarding;
}

export interface HandshakeRequest {
  requestedContractVersion: string;
}

export interface HandshakeResponse {
  contractVersion: string;
  compatible: boolean;
}

/** 空请求就是空对象，与后端 EmptyRequest 对应。 */
export type EmptyRequest = Record<string, never>;

export interface ListWindowsResponse {
  windows: WindowInfo[];
  /** 采集时刻，Unix 毫秒。仅用于排序与诊断。 */
  capturedAtMs: number;
}

export interface UndoLastResponse {
  undoState: UndoState;
}

export interface ListHotkeyBindingsResponse {
  bindings: HotkeyBinding[];
}

/** 整张目标表。chord 为 null 表示该动作解绑。 */
export interface SetHotkeyBindingsRequest {
  bindings: HotkeyBinding[];
}

export interface SetHotkeyBindingsResponse {
  outcome: HotkeyApplyOutcome;
  /** 执行后的回读表：applied 为目标表，rolled_back 为恢复后的原表。 */
  bindings: HotkeyBinding[];
  /** rolled_back / rollback_failed 时必填，指明注册失败的那一条。 */
  failedAction: HotkeyAction | null;
  failedChord: string | null;
}

export interface GetSettingsResponse {
  settings: Settings;
}

export interface SetSettingsRequest {
  settings: Settings;
}

export interface SetSettingsResponse {
  settings: Settings;
}

export interface WindowsChangedEvent {
  contractVersion: string;
  /** 全量快照而不是增量差异，前端无需处理乱序与缺失更新。 */
  windows: WindowInfo[];
  changedAtMs: number;
}

export interface UndoStateChangedEvent {
  contractVersion: string;
  undoState: UndoState;
  changedAtMs: number;
}

export type OperationPhase = "started" | "running" | "finishing";

export interface OperationProgressEvent {
  contractVersion: string;
  operationId: string;
  phase: OperationPhase;
  /** 后端稳定码，不传自由文本。 */
  detailCode: string | null;
  changedAtMs: number;
}

export type OperationOutcome = "succeeded" | "failed" | "cancelled";

export interface OperationFinishedEvent {
  contractVersion: string;
  operationId: string;
  outcome: OperationOutcome;
  /** outcome 为 failed 时必填。 */
  error: IpcError | null;
  changedAtMs: number;
}

/**
 * 线缆上的统一错误。前端判分支用 code，不解析 message；
 * message 是可直接展示的泛化文案，不含窗口标题与用户数据。
 */
export type IpcError =
  | { code: "not_implemented"; message: string; command: string }
  | { code: "incompatible_contract"; message: string; expected: string; actual: string }
  | { code: "invalid_argument"; message: string; field: string; reason: string }
  | { code: "window_not_found"; message: string; windowId: string }
  | { code: "busy"; message: string; reasonCode: string }
  | { code: "undo_empty"; message: string }
  | {
      code: "hotkey_invalid_chord";
      message: string;
      action: HotkeyAction;
      chord: string;
      reasonCode: HotkeyErrorCode;
    }
  | { code: "hotkey_target_duplicates"; message: string; groups: HotkeyDuplicateGroup[] }
  | { code: "hotkey_target_reserved"; message: string; hits: HotkeyReservedHit[] }
  | { code: "internal"; message: string };

/** 契约全部命令名。模拟适配器的故障注入按此键配置。 */
export type IpcCommandName =
  | "ipc_handshake"
  | "list_windows"
  | "get_undo_state"
  | "undo_last"
  | "retry_undo"
  | "abandon_undo"
  | "list_hotkey_bindings"
  | "set_hotkey_bindings"
  | "get_settings"
  | "set_settings";

/** 全部命令名的稳定清单，与样例文件的 commands 键集对拍。 */
export const IPC_COMMAND_NAMES: readonly IpcCommandName[] = [
  "ipc_handshake",
  "list_windows",
  "get_undo_state",
  "undo_last",
  "retry_undo",
  "abandon_undo",
  "list_hotkey_bindings",
  "set_hotkey_bindings",
  "get_settings",
  "set_settings",
];

/** 全部枚举的线缆值清单。与样例 enums 段逐项比对，任一端增删改值即红。 */
export const WINDOW_STATES: readonly WindowState[] = ["normal", "minimized", "maximized"];
export const UNDO_PHASES: readonly UndoPhase[] = [
  "idle",
  "pending",
  "restoring",
  "retry_required",
];
export const HOTKEY_ACTIONS: readonly HotkeyAction[] = [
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
export const WINDOW_BACKGROUNDS: readonly WindowBackground[] = [
  "mica",
  "mica_alt",
  "acrylic",
  "solid",
];
export const MOTION_LEVELS: readonly MotionLevel[] = ["off", "reduced", "full"];
export const OPERATION_PHASES: readonly OperationPhase[] = [
  "started",
  "running",
  "finishing",
];
export const OPERATION_OUTCOMES: readonly OperationOutcome[] = [
  "succeeded",
  "failed",
  "cancelled",
];
export const HOTKEY_APPLY_OUTCOMES: readonly HotkeyApplyOutcome[] = [
  "applied",
  "rolled_back",
  "rollback_failed",
];
export const IPC_ERROR_CODES: readonly IpcError["code"][] = [
  "not_implemented",
  "incompatible_contract",
  "invalid_argument",
  "window_not_found",
  "busy",
  "undo_empty",
  "hotkey_invalid_chord",
  "hotkey_target_duplicates",
  "hotkey_target_reserved",
  "internal",
];

/** 事件违规原因：版本不合，或负载形状不合。 */
export type ContractViolationReason = "incompatible_version" | "invalid_payload";

/**
 * 一次事件契约违规报告。经 onContractViolation 回调送达业务层，
 * 只含事件名与字段路径，不含负载内容（不带标题等用户数据）。
 */
export interface ContractViolation {
  eventName: string;
  field: string;
  reasonCode: ContractViolationReason;
}
