// 主窗口（M3a 最小界面，#171）：设置首页“常规”，只读展示自动适配状态，
// 撤销失败时在最上方给撤销处（重试 / 放弃）。完整设置页与开关写入留到 M5。
import { useEffect, useState } from "react";
import { AutoFitStatusCard } from "./auto-fit/AutoFitStatusCard";
import { UndoPanel } from "./auto-fit/UndoPanel";
import type { MainUndoActions } from "./auto-fit/undo-actions";
import { OnboardingDialog } from "./OnboardingDialog";
import type { IpcClient } from "./ipc";
import type { Settings } from "./ipc/types";
import type { AutoFitMainClient } from "./ipc/m3a-auto-fit-client";

export interface AppProps {
  autoFit: AutoFitMainClient;
  undo: MainUndoActions;
  settings?: IpcClient;
}

export function App({ autoFit, undo, settings: settingsClient }: AppProps) {
  const [settings, setSettings] = useState<Settings | null>(null);
  useEffect(() => {
    if (!settingsClient) return;
    let active = true;
    void settingsClient.getSettings().then((response) => {
      if (active) setSettings(response.settings);
    }).catch(() => undefined);
    return () => { active = false; };
  }, [settingsClient]);
  // 旧版本与新库都可能省略这个可选字段。读取失败则保留关闭状态。
  const ask = settings && (settings.autoFitOnboarding ?? "unseen") === "unseen";
  return (
    <>
      <main className="app-shell" inert={!!ask}>
        <h1 className="page-title">常规</h1>
        <UndoPanel actions={undo} />
        <AutoFitStatusCard client={autoFit} />
      </main>
      {ask && settingsClient && (
        <OnboardingDialog client={settingsClient} settings={settings} onComplete={setSettings} />
      )}
    </>
  );
}
