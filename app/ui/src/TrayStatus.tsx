import { useEffect, useRef, useState } from "react";
import { TrayManagement } from "./TrayManagement";
import { TrayIcon } from "./TrayIcon";
import type { TauriIpcClient, TrayMode } from "./ipc/real";

const messages = {
  pending: ["正在读取", "正在核对本次运行的适配范围。"],
  unavailable: ["未连接", "暂时无法读取后台状态，请重新连接。"],
  manual: ["自动适配未开启", "全局授权仅本次运行有效，开启前会请你确认。"],
  global: ["已开启，等待新窗口", "仅在有明显改善时调整合格的新窗口。"],
  listed: ["仅适配指定应用", "只评估列表中已启用应用的新窗口。"],
  disabled: ["列表中的应用均已停用", "可在应用管理中重新启用需要适配的应用。"],
  paused: ["自动适配已暂停", "暂停期间不自动调整。恢复前会请你确认原有适配范围。"],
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
  function button(control: Control) {
    if (!controls.includes(control)) return null;
    return <button key={control} type="button" className="tray-action" data-tray-control={control}
      aria-disabled={checking} onClick={() => activate(control)}>
      {mode !== "pending" && control === "pause" && <TrayIcon name={resume ? "play" : "pause"} size={16}/>}
      {mode === "pending" ? "正在核对…" : labels[control]}
    </button>;
  }
  return <TrayManagement
    mode={mode} title={title} hint={readOnly ? "请在托盘中核对状态。" : hint} checking={checking}
    notice={busy && mode !== "pending" ? "正在核对…" : notice}
    statusAction={button("reconnect") ?? button("pause")}
    globalAction={button("global")} exceptionsAction={button("exceptions")}
  />;
}
