// 主窗口（M3a 最小界面，#171）：设置首页“常规”，只读展示自动适配状态，
// 撤销失败时在最上方给撤销处（重试 / 放弃）。完整设置页与开关写入留到 M5。
import { AutoFitStatusCard } from "./auto-fit/AutoFitStatusCard";
import { UndoPanel } from "./auto-fit/UndoPanel";
import type { MainUndoActions } from "./auto-fit/undo-actions";
import type { AutoFitMainClient } from "./ipc/m3a-auto-fit-client";

export interface AppProps {
  autoFit: AutoFitMainClient;
  undo: MainUndoActions;
}

export function App({ autoFit, undo }: AppProps) {
  return (
    <main className="app-shell">
      <h1 className="page-title">常规</h1>
      <UndoPanel actions={undo} />
      <AutoFitStatusCard client={autoFit} />
    </main>
  );
}
