// 主窗撤销处用到的 v1 撤销命令子集（#171）。真实环境直接传 IpcClient，
// 演示时由模拟后端提供联动实现；组件只依赖这几个方法，便于测试注入。
import type { IpcClient } from "../ipc/client";

export type MainUndoActions = Pick<
  IpcClient,
  "getUndoState" | "retryUndo" | "abandonUndo" | "onUndoStateChanged"
>;
