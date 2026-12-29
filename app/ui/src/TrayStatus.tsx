import { useEffect, useRef, useState } from "react";
import "./tray-status.css";
import type { TauriIpcClient, TrayMode, TrayPolicy } from "./ipc/real";

const messages = {
  pending: ["正在读取", "正在核对本次运行的适配范围。"],
  unavailable: ["未连接", "无法确认，请检查托盘。"],
  manual: ["自动适配未开启", "全局适配只调整合格新窗口的大小和位置，应用可能记住变化。"],
  global: ["已开启，等待新窗口", "仅调整合格新窗口。结束全局适配后，本次已启用的单独规则仍生效。"],
  listed: ["仅适配指定应用", "开启全局后也会评估其他应用的新窗口，不会启用已停用的规则。"],
  disabled: ["列表中的应用均已停用", "开启全局后仍会跳过已停用的应用。"],
  paused: ["自动适配已暂停", "恢复前会确认原有适配范围。仅移除长期例外不会恢复自动适配。"],
};

type Action = "pause" | "global" | "exceptions" | "memory" | "exclusions";
type Source = Pick<TauriIpcClient, "readTrayMode" | "watchTrayMode" | "readTrayPolicy" | "setTrayPaused"
  | "setTrayGlobal" | "openTrayExceptions" | "setTrayMemory" | "openTrayExclusions">;
type Shown = { mode: TrayMode; memory: TrayPolicy["memory"] | "legacy" };
const feedback = {
  settled: "",
  cancelled: "已取消。",
  skipped: "本次运行将跳过这款应用。",
  excluded: "已设为始终跳过，重启后仍有效。",
  restored: "已移除本次例外，其他限制仍有效。",
  empty: "暂无可核实的应用，已有例外仍保留。",
  conflict: "操作未执行，请核对当前状态。",
  unavailable: "无法确认，请检查托盘。",
};

type Control = Action | "reconnect";
function controlsFor({ mode, memory }: Shown, blocked: boolean): Control[] {
  if (blocked || mode === "unavailable" || memory === "legacy") return ["reconnect"];
  if (mode === "global") return memory === "off"
    ? ["pause", "global", "memory", "exceptions", "exclusions"]
    : ["pause", "memory", "exceptions", "exclusions"];
  if (mode === "paused") return memory === "paused"
    ? ["pause", "memory", "exclusions"] : ["pause", "exclusions"];
  return mode === "listed" ? ["global", "memory", "pause", "exclusions"] : ["global", "memory", "exclusions"];
}

function describe(policy: Shown | null, readOnly: boolean) {
  const mode = policy?.mode ?? "pending";
  const [title, hint] = messages[mode];
  if (!policy || mode === "unavailable") return ["智能适配", title, hint];
  if (readOnly) return ["本次状态 · 只读", title, "无法确认，请检查托盘。"];
  if (policy.memory === "legacy") return ["本次状态 · 只读", title, "无法确认授权期限，请检查托盘。"];
  if (policy.memory === "paused") return ["全局适配 · 重启后仍暂停", title,
    "确认恢复后，重启适窗也会继续适配。撤回全局授权不会恢复单独规则。"];
  if (policy.memory === "active") return ["全局适配 · 重启后继续", title,
    "暂停状态会保留。「始终跳过」可添加或移除长期例外。"];
  return [mode === "global" ? "全局适配 · 仅本次" : "本次运行", title, hint];
}

export function TrayStatus({ client }: { client: Source }) {
  const [policy, setPolicy] = useState<Shown | null>(null);
  const [controls, setControls] = useState<Control[]>([]);
  const [attempt, retry] = useState(0);
  const [busy, setBusy] = useState(false);
  const [readOnly, setReadOnly] = useState(false);
  const [notice, setNotice] = useState("");
  const submit = useRef<((shown: Shown, action: Action) => void) | null>(null);

  useEffect(() => {
    setPolicy(null);
    setBusy(false);
    setReadOnly(false);
    setNotice("");
    let active = true;
    let generation = 0;
    let writing = false;
    let blocked = false;
    // 回包与失效通知可能乱序。将反馈留给命令之后最新的那次有效读取。
    let pendingNotice: string | undefined;
    let legacy = false;
    let trusted: Shown | undefined;
    let stop: (() => void) | undefined;
    const disconnect = () => {
      if (!active) return;
      active = false;
      stop?.();
      setBusy(false);
      setNotice("");
      setReadOnly(false);
      setControls(["reconnect"]);
      setPolicy({ mode: "unavailable", memory: "unknown" });
    };
    const refresh = async () => {
      if (!active) return;
      const current = ++generation;
      trusted = undefined;
      // 未知期间只保留一个不可执行的占位按钮，优先复用焦点所在节点。
      const focused = document.activeElement?.getAttribute("data-tray-control");
      setControls(previous => previous.length ? [previous.find(item => item === focused) ?? previous[0]] : []);
      setPolicy(null);
      if (!stop || document.hidden) return;
      try {
        const snapshot = legacy ? null : await client.readTrayPolicy();
        if (!active || generation !== current) return;
        legacy = snapshot === null;
        const result: Shown = snapshot ?? { mode: await client.readTrayMode(), memory: "legacy" };
        if (active && generation === current) {
          trusted = result;
          setPolicy(result);
          setControls(controlsFor(result, blocked));
          if (!writing) {
            setBusy(false);
            setNotice(result.mode === "unavailable" || legacy ? "" : pendingNotice ?? "");
            pendingNotice = undefined;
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
        const result = action === "exclusions" ? await client.openTrayExclusions()
          : action === "exceptions" ? await client.openTrayExceptions()
          : action === "memory" ? await client.setTrayMemory(shown.memory === "off")
          : action === "global" ? await client.setTrayGlobal(shown.mode !== "global")
          : await client.setTrayPaused(shown.mode !== "paused");
        if (!active) return;
        pendingNotice = feedback[result];
        if (action === "pause" && result === "cancelled" && shown.mode === "paused") {
          pendingNotice = "已取消恢复。";
        } else if (action === "exclusions" && result === "restored") {
          pendingNotice = "已移除长期例外，其他限制仍有效。";
        } else if (action === "exclusions" && result === "empty") {
          pendingNotice = "例外未变。请打开应用并退出最大化后重试。";
        }
      } catch {
        if (!active) return;
        blocked = true;
        setReadOnly(true);
        pendingNotice = "";
      }
      // 事件可能先于回包。只有命令结束后的最新读取才可解锁下一次操作。
      writing = false;
      void refresh();
    };
    void client.watchTrayMode(() => {
      if (active && !writing) setNotice("");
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

  const mode = policy?.mode ?? "pending";
  const checking = busy || mode === "pending";
  const resume = mode === "paused" && !readOnly;
  const labels: Record<Control, string> = {
    reconnect: "重新连接",
    pause: resume ? "恢复自动适配" : "暂停自动适配",
    global: mode === "global" ? "结束本次全局" : "仅本次开启",
    memory: policy?.memory === "off" ? "重启后继续" : "撤回全局授权",
    exceptions: "本次例外",
    exclusions: mode === "global" ? "始终跳过" : "移除长期例外",
  };
  function activate(control: Control) {
    if (busy || !policy) return;
    if (control === "reconnect") retry(n => n + 1);
    else submit.current?.(policy, control);
  }
  const [kicker, title, hint] = describe(policy, readOnly);
  return <main className="app-shell tray-page">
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
        <div><div className="tray-kicker">{kicker}</div><h2><span role="status" aria-busy={checking}>{title}</span></h2></div>
      </div>
      <p className="card-body">{hint}</p>
      <div className="button-row" data-count={controls.length}>
        {controls.map(control => {
          const primary = control === "pause" && resume;
          return <button key={control} data-tray-control={control} type="button"
            className={`button tray-action ${primary ? "button--primary" : "button--secondary"}`}
            aria-disabled={checking} onClick={() => activate(control)}>
            {mode === "pending" ? "正在核对…" : labels[control]}
          </button>;
        })}
      </div>
      <span className="tray-notice" aria-live="polite">{busy && mode !== "pending" ? "正在核对…" : notice}</span>
    </section>
    <p className="card-hint">可在托盘暂停或撤销调整。关闭此页后，适窗继续在托盘运行。</p>
  </main>;
}
