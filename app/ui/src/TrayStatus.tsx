import { useEffect, useRef, useState } from "react";
import "./tray-status.css";
import type { TauriIpcClient, TrayMode } from "./ipc/real";

const messages = {
  pending: ["正在读取", "正在核对本次运行的适配范围。"],
  unavailable: ["未连接", "暂时无法读取后台状态，请重新连接。"],
  manual: ["自动适配未开启", "可以手动试调当前窗口。开启后，仅在有明显改善时调整合格的新窗口。"],
  global: ["已开启，等待新窗口", "只在有明显改善时调整合格的新窗口。已有窗口和跳过的应用保持原样。"],
  listed: ["仅适配指定应用", "只评估列表中已启用应用的新窗口。"],
  disabled: ["列表中的应用均已停用", "可在应用管理中重新启用需要适配的应用。"],
  paused: ["自动适配已暂停", "暂停期间不会自动调整新窗口，仍可手动试调和撤销。"],
};

type Action = "pause" | "global" | "exceptions";
type Source = Pick<TauriIpcClient, "readTrayMode" | "watchTrayMode" | "setTrayPaused" | "setTrayGlobal" | "openTrayExceptions">;
const feedback = {
  settled: "",
  cancelled: "已取消。",
  skipped: "本次运行将跳过这款应用。",
  restored: "从这款应用的下一个新窗口开始评估。",
  empty: "暂无可跳过或恢复的应用。",
  conflict: "操作未执行，请核对当前状态。",
  unavailable: "未能确认结果，请检查托盘。",
};

type Control = Action | "reconnect";
function controlsFor(mode: TrayMode, blocked: boolean): Control[] {
  if (blocked || mode === "unavailable") return ["reconnect"];
  if (mode === "global") return ["pause", "exceptions", "global"];
  if (mode === "listed") return ["global", "pause"];
  return mode === "paused" ? ["pause"] : ["global"];
}

export function TrayStatus({ client }: { client: Source }) {
  const [mode, setMode] = useState<TrayMode | "pending">("pending");
  const [controls, setControls] = useState<Control[]>([]);
  const [attempt, retry] = useState(0);
  const [busy, setBusy] = useState(false);
  const [readOnly, setReadOnly] = useState(false);
  const [notice, setNotice] = useState("");
  const submit = useRef<((shown: TrayMode, action: Action) => void) | null>(null);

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
      setControls(["reconnect"]);
      setMode("unavailable");
    };
    const refresh = async () => {
      if (!active) return;
      const current = ++generation;
      trusted = undefined;
      // 未知期间只保留一个不可执行的占位按钮，优先复用焦点所在节点。
      const focused = document.activeElement?.getAttribute("data-tray-control");
      setControls(previous => previous.length ? [previous.find(item => item === focused) ?? previous[0]] : []);
      setMode("pending");
      if (!stop || document.hidden) return;
      try {
        const result = await client.readTrayMode();
        if (active && generation === current) {
          trusted = result;
          setMode(result);
          setControls(controlsFor(result, blocked));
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
    submit.current = async (shown, action) => {
      if (!active || blocked || writing || document.hidden || shown !== trusted) return;
      if (!controlsFor(shown, blocked).includes(action)) return;
      writing = true;
      setBusy(true);
      setNotice("");
      try {
        const result = action === "exceptions" ? await client.openTrayExceptions()
          : action === "global" ? await client.setTrayGlobal(shown !== "global")
          : await client.setTrayPaused(shown !== "paused");
        if (!active) return;
        pendingNotice = action === "pause" && result === "cancelled" && shown === "paused"
          ? "已取消恢复。" : feedback[result];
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
  const resume = mode === "paused" && !readOnly;
  const labels: Record<Control, string> = {
    reconnect: "重新连接",
    pause: resume ? "恢复自动适配" : "暂停自动适配",
    global: mode === "global" ? "结束全局适配" : "开启全局适配",
    exceptions: "应用例外",
  };
  function activate(control: Control) {
    if (busy || mode === "pending") return;
    if (control === "reconnect") retry(n => n + 1);
    else submit.current?.(mode, control);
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
      <div className="button-row">
        {controls.map(control => {
          const primary = control === "pause" ? resume : control === "global" && mode !== "global" && mode !== "pending";
          return <button key={control} data-tray-control={control} type="button"
            className={`button tray-action ${primary ? "button--primary" : "button--secondary"}`}
            aria-disabled={checking} onClick={() => activate(control)}>
            {mode === "pending" ? "正在核对…" : labels[control]}
          </button>;
        })}
      </div>
      <span className="tray-notice" aria-live="polite">{busy && mode !== "pending" ? "正在核对…" : notice}</span>
    </section>
    <p className="card-body">{mode === "unavailable" || mode === "pending" || readOnly
      ? "关闭此页后，适窗继续在托盘运行。"
      : resume ? "恢复前会请你确认原有适配范围。"
      : mode === "global" ? "结束全局适配后，已单独启用的应用仍会自动适配。"
      : "全局授权仅本次运行有效。已停用的应用仍会跳过。"}</p>
  </main>;
}
