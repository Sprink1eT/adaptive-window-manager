import { useEffect, useState } from "react";
import type { TauriIpcClient, TrayMode } from "./ipc/real";

const messages = {
  pending: ["正在读取", "正在核对本次运行的适配范围。"],
  unavailable: ["未连接", "暂时无法读取后台状态，请重新连接。"],
  manual: ["自动适配未开启", "可以手动试调当前窗口。新窗口不会自动调整。"],
  global: ["已开启，等待新窗口", "仅评估符合条件的新窗口。已经打开的窗口和已排除的应用保持原样。"],
  listed: ["仅适配指定应用", "只评估列表中已启用应用的新窗口。"],
  disabled: ["列表中的应用均已停用", "可在应用管理中重新启用需要适配的应用。"],
  paused: ["自动适配已暂停", "暂停期间不会自动调整新窗口，仍可手动试调和撤销。"],
};

type Source = Pick<TauriIpcClient, "readTrayMode" | "watchTrayMode">;

export function TrayStatus({ client }: { client: Source }) {
  const [mode, setMode] = useState<TrayMode | "pending">("pending");
  const [attempt, retry] = useState(0);
  useEffect(() => {
    let active = true;
    let generation = 0;
    let stop: (() => void) | undefined;
    const disconnect = () => {
      if (!active) return;
      active = false;
      stop?.();
      setMode("unavailable");
    };
    const refresh = async () => {
      if (!active) return;
      const current = ++generation;
      setMode("pending");
      if (!stop || document.hidden) return;
      try {
        const result = await client.readTrayMode();
        if (active && generation === current) setMode(result);
      } catch {
        if (generation === current) disconnect();
      }
    };
    // 订阅成功前发生的通知由首次读取覆盖。任何旧请求都不得覆盖后续结果。
    void client.watchTrayMode(refresh, disconnect).then((off) => {
      if (!active) return off();
      stop = off;
      void refresh();
    }, disconnect);
    document.addEventListener("visibilitychange", refresh);
    return () => {
      document.removeEventListener("visibilitychange", refresh);
      if (active) stop?.();
      active = false;
    };
  }, [client, attempt]);

  const [title, hint] = messages[mode];
  return <main className="app-shell">
    <header className="page-header">
      <h1 className="page-title">智能适配</h1>
    </header>
    <section className="card" role="status" aria-atomic="true">
      <div className="tray-state">
        <svg aria-hidden="true" width="54" height="54" viewBox="0 0 64 64">
          <path d="M32 15V9" stroke="currentColor" strokeWidth="3"/>
          <circle cx="32" cy="7" r="4"/>
          <rect x="5" y="14" width="54" height="43" rx="18"/>
          <path className="tray-finder" d="M19 23h-3v4m29-4h3v4M16 43v4h3m29-4v4h-3"/>
          <path className="tray-eyes" d="M25 32v7m14-7v7"/>
        </svg>
        <div><div className="tray-kicker">本次运行</div><h2>{title}</h2></div>
      </div>
      <p className="card-body">{hint}</p>
      {mode === "unavailable" && <div className="button-row">
        <button type="button" className="button button--secondary" onClick={() => {
          setMode("pending");
          retry(n => n + 1);
        }}>重新连接</button>
      </div>}
    </section>
    <p className="card-body">通过托盘图标管理适配。关闭此页后，适窗继续在托盘运行。</p>
  </main>;
}
