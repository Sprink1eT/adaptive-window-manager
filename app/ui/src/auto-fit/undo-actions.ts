// 主窗撤销处用到的 v1 撤销命令子集（#171）。真实环境直接传 IpcClient，
// 提示演示后端只联动重试和放弃，没有独立撤销历史，不能用提示撤销替代 undoLast。
import type { IpcClient } from "../ipc/client";

export type MainUndoActions = Pick<
  IpcClient,
  "getUndoState" | "retryUndo" | "abandonUndo" | "onUndoStateChanged"
> & Partial<Pick<IpcClient, "undoLast">>;
