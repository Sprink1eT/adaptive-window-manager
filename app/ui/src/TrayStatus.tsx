import { useEffect, useRef, useState } from "react";
import "./tray-status.css";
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

type Source = Pick<TauriIpcClient, "readTrayMode" | "watchTrayMode" | "setTrayPaused">;
const feedback = {
  settled: "",
  cancelled: "已取消恢复。",
  conflict: "操作未执行，请核对当前状态。",
  unavailable: "未能确认结果，请检查托盘。",
};

export function TrayStatus({ client }: { client: Source }) {
  const [mode, setMode] = useState<TrayMode | "pending">("pending");
  const [hasButton, setHasButton] = useState(false);
  const [attempt, retry] = useState(0);
  const [busy, setBusy] = useState(false);
  const [readOnly, setReadOnly] = useState(false);
  const [notice, setNotice] = useState("");
  const submit = useRef<((shown: TrayMode) => void) | null>(null);

  useEffect(() => {
    setMode("pending");
    setBusy(false);
    setReadOnly(false);
    setNotice("");
    let active = true;
    let generation = 0;
    let writing = false;
    let blocked = false;
    // 回包与失效通知可能乱序。将反馈留给命令之后最新的那次有效读取。
    let pendingNotice: string | undefined;
    let trusted: TrayMode | undefined;
    let stop: (() => void) | undefined;
    const disconnect = () => {
      if (!active) return;
      active = false;
      stop?.();
      setBusy(false);
      setNotice("");
      setReadOnly(false);
      setHasButton(true);
      setMode("unavailable");
    };
    const refresh = async () => {
      if (!active) return;
      const current = ++generation;
      trusted = undefined;
      setMode("pending");
      if (!stop || document.hidden) return;
      try {
        const result = await client.readTrayMode();
        if (active && generation === current) {
          trusted = result;
          setMode(result);
          setHasButton(blocked || (result !== "manual" && result !== "disabled"));
          if (!writing) {
            setBusy(false);
            if (pendingNotice !== undefined) {
              setNotice(pendingNotice);
              pendingNotice = undefined;
            }
          }
        }
      } catch {
        if (generation === current) disconnect();
      }
    };
    submit.current = async (shown) => {
      if (!active || blocked || writing || document.hidden || shown !== trusted) return;
      if (shown !== "global" && shown !== "listed" && shown !== "paused") return;
      writing = true;
      setBusy(true);
      setNotice("");
      try {
        const result = await client.setTrayPaused(shown !== "paused");
        if (!active) return;
        pendingNotice = feedback[result];
      } catch {
        if (!active) return;
        blocked = true;
        setReadOnly(true);
        pendingNotice = "暂时只能查看，请从托盘操作。";
      }
      // 事件可能先于回包。只有命令结束后的最新读取才可解锁下一次操作。
      writing = false;
      void refresh();
    };
    void client.watchTrayMode(() => {
      if (active && !writing && !blocked) setNotice("");
      void refresh();
    }, disconnect).then((off) => {
      if (!active) return off();
      stop = off;
      void refresh();
    }, disconnect);
    document.addEventListener("visibilitychange", refresh);
    return () => {
      submit.current = null;
      document.removeEventListener("visibilitychange", refresh);
      if (active) stop?.();
      active = false;
    };
  }, [client, attempt]);

  const checking = busy || mode === "pending";
  const reconnect = mode === "unavailable" || readOnly;
  const resume = mode === "paused" && !readOnly;
  function activate() {
    if (busy || mode === "pending") return;
    if (reconnect) retry(n => n + 1);
    else submit.current?.(mode);
  }
  const [title, hint] = messages[mode];
  return <main className="app-shell">
    <header className="page-header">
      <h1 className="page-title">智能适配</h1>
    </header>
    <section className="card">
      <div className="tray-state">
        <svg aria-hidden="true" width="54" height="54" viewBox="0 0 64 64">
          <path d="M32 15V9" stroke="currentColor" strokeWidth="3"/>
          <circle cx="32" cy="7" r="4"/>
          <rect x="5" y="14" width="54" height="43" rx="18"/>
          <path className="tray-finder" d="M19 23h-3v4m29-4h3v4M16 43v4h3m29-4v4h-3"/>
          <path className="tray-eyes" d="M25 32v7m14-7v7"/>
        </svg>
        <div><div className="tray-kicker">本次运行</div><h2><span role="status" aria-busy={checking}>{title}</span></h2></div>
      </div>
      <p className="card-body">{hint}</p>
      {(hasButton || notice) && <div className="button-row">
        {hasButton && <button type="button"
          className={`button tray-action ${resume ? "button--primary" : "button--secondary"}`}
          aria-disabled={checking} onClick={activate}>
          {checking ? "正在核对…" : reconnect ? "重新连接" : resume ? "恢复自动适配" : "暂停自动适配"}
        </button>}
        <span className="tray-notice" aria-live="polite">{notice}</span>
      </div>}
    </section>
    <p className="card-body">{resume ? "恢复前会请你确认原有适配范围。" : "关闭此页后，适窗继续在托盘运行。"}</p>
  </main>;
}
