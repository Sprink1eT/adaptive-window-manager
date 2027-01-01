import { useEffect, useRef, useState } from "react";
import type { HotkeySubmission } from "./TrayHotkeys";
import { TrayManagement } from "./TrayManagement";
import { TrayIcon } from "./TrayIcon";
import type { GroupTarget, LoginTarget, TauriIpcClient, TrayMode, TrayPolicy } from "./ipc/real";

const messages = {
  pending: ["正在读取", "正在读取当前运行状态…"],
  unavailable: ["未连接", "无法确认，请检查托盘。"],
  manual: ["自动适配未开启", "当前不会自动调整新窗口，可先用快捷键手动试调。"],
  global: ["已开启，等待新窗口", "只在有明显改善时调整合格的新窗口。"],
  listed: ["仅适配指定应用", "只评估已单独启用的应用的新窗口。"],
  disabled: ["列表中的应用均已停用", "开启后仍会跳过已停用应用。"],
  paused: ["自动适配已暂停", "恢复前会请你确认原有的适配范围。"],
};

type Action = "pause" | "global" | "exceptions" | "memory" | "exclusions";
export type NoticeTone = "info" | "success" | "caution" | "danger";
type Source = Pick<TauriIpcClient, "openTrayRules" | "openTrayUndo" | "readTrayHotkeys" | "setTrayHotkeys"
  | "readTrayLogin" | "setTrayLogin"
  | "readTrayGroups" | "setTrayGroups" | "readTrayRecent" | "readTrayMode" | "watchTrayMode" | "readTrayPolicy" | "setTrayPaused"
  | "setTrayGlobal" | "readTrayExceptionActions" | "openTrayExceptions" | "setTrayMemory" | "openTrayExclusions">;
type Shown = { client: Source; attempt: number; mode: TrayMode; memory: TrayPolicy["memory"] | "legacy" };
type ActionFeedback = (policy: object, message: string) => void;
type LoginSubmission = { login: LoginTarget; receive: ActionFeedback };
const loginFeedback = {
  settled: "",
  cancelled: "已取消。",
  conflict: "状态有变化，未执行。",
  unavailable: "操作结果未确认。",
};

const ruleFeedback = {
  disabled: "已停用该应用的单独适配。",
  enabled: "已重新启用该规则，仍遵守暂停和例外设置。",
  removed: "已移除规则，本次运行仍会跳过该应用。",
  session_only: "本次已停止适配该应用，未能保存。重启后请核对规则。",
  cancelled: "已取消管理操作。",
  empty: "当前没有可管理的应用规则。",
  conflict: "状态有变化，未修改规则。",
  unavailable: "无法确认操作结果，请在原生面板核对。",
};

const undoFeedback = {
  accepted: "",
  cancelled: "已取消撤销。",
  empty: "当前没有可撤销的记录。",
  conflict: "状态已变化，未撤销。",
  unavailable: "暂时无法确认撤销结果，请检查原窗口。",
};

const feedback = {
  settled: "",
  cancelled: "已取消。",
  skipped: "本次运行将跳过这款应用。",
  excluded: "已设为始终跳过，重启后仍有效。",
  restored: "已移除本次例外，其他限制仍有效。",
  empty: "当前没有可添加或移除的应用，已有例外保持不变。",
  conflict: "操作未执行，请核对当前状态。",
  unavailable: "无法确认，请检查托盘。",
};

function toneFor(outcome: keyof typeof feedback): NoticeTone {
  if (outcome === "skipped" || outcome === "excluded" || outcome === "restored") return "success";
  if (outcome === "unavailable") return "danger";
  if (outcome === "cancelled" || outcome === "empty" || outcome === "conflict") return "caution";
  return "info";
}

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
    "确认恢复后，重启适窗也会继续适配。"];
  if (policy.memory === "active") return ["全局适配 · 重启后继续", title, hint];
  if (mode === "global") return ["全局适配 · 仅本次", title, hint];
  if (mode === "paused") return ["本次运行", title, hint];
  return ["全局适配 · 未开启", title, hint];
}

export function TrayStatus({ client }: { client: Source }) {
  const [latest, setPolicy] = useState<Shown | null>(null);
  const [controls, setControls] = useState<Control[]>([]);
  const [attempt, retry] = useState(0);
  const policy = latest?.client === client && latest.attempt === attempt ? latest : null;
  const [busy, setBusy] = useState(false);
  const [readOnly, setReadOnly] = useState(false);
  const [notice, setNotice] = useState<{ text: string; tone: NoticeTone }>({ text: "", tone: "info" });
  const [groupNotice, setGroupNotice] = useState("");
  const [loginLocked, lockLogin] = useState<Source>();
  const [missingRules, setMissingRules] = useState(false);
  const [missingUndo, setMissingUndo] = useState(false);
  const [missingGroups, setMissingGroups] = useState(false);
  // 即使提交时切到其他页面，旧端缺命令或系统占键未清理也必须保留到下次核对。
  const [keyWarning, warn] = useState<{ client: Source; reason: "legacy" | "restart_required" }>();
  const submit = useRef<((shown: Shown, action: Action | GroupTarget | HotkeySubmission | LoginSubmission | { rules: ActionFeedback } | ActionFeedback) => void) | null>(null);

  useEffect(() => {
    setPolicy(null);
    setBusy(false);
    setGroupNotice("");
    setMissingGroups(false);
    setMissingUndo(false);
    setMissingRules(false);
    setReadOnly(false);
    setNotice({ text: "", tone: "info" });
    let active = true;
    let generation = 0;
    let writing = false;
    let blocked = false;
    // 回包与失效通知可能乱序。将反馈留给命令之后最新的那次有效读取。
    let pendingNotice: { text: string; tone: NoticeTone } | undefined;
    let rulesInterrupted = false;
    let afterRules: ((verified: Shown) => void) | undefined;
    let legacy = false;
    let trusted: Shown | undefined;
    let stop: (() => void) | undefined;
    const disconnect = () => {
      if (!active) return;
      active = false;
      stop?.();
      setBusy(false);
      setNotice({ text: "", tone: "info" });
      setGroupNotice("");
      setReadOnly(false);
      setControls(["reconnect"]);
      setPolicy({ client, attempt, mode: "unavailable", memory: "unknown" });
    };
    const refresh = async () => {
      if (!active) return;
      const current = ++generation;
      trusted = undefined;
      // 未知期间只保留一个不可执行的占位按钮，优先复用焦点所在节点。
      const focused = document.activeElement?.getAttribute("data-tray-control");
      setControls(previous => previous.length ? [previous.find(item => item === focused) ?? previous[0]] : []);
      setPolicy(null);
      if (document.hidden) rulesInterrupted = true;
      if (!stop || document.hidden) return;
      try {
        const snapshot = legacy ? null : await client.readTrayPolicy();
        if (!active || generation !== current) return;
        legacy = snapshot === null;
        const result: Shown = snapshot ? { ...snapshot, client, attempt }
          : { client, attempt, mode: await client.readTrayMode(), memory: "legacy" };
        if (active && generation === current) {
          if (result.mode === "unavailable") rulesInterrupted = true;
          trusted = result;
          setPolicy(result);
          setControls(controlsFor(result, blocked));
          if (!writing) {
            setBusy(false);
            setNotice(result.mode === "unavailable" || legacy ? { text: "", tone: "info" } : pendingNotice ?? { text: "", tone: "info" });
            pendingNotice = undefined;
            if (!legacy && result.mode !== "unavailable" && !document.hidden) afterRules?.(result);
            afterRules = undefined;
          }
          return result;
        }
      } catch {
        if (generation === current) disconnect();
      }
    };
    submit.current = async (shown, action) => {
      if (!active || blocked || writing || document.hidden || shown !== trusted) return;
      if (shown.mode === "unavailable" || shown.memory === "legacy") return;
      if (typeof action === "string" && !controlsFor(shown, blocked).includes(action)) return;
      writing = true;
      setBusy(true);
      setNotice({ text: "", tone: "info" });
      setGroupNotice("");
      if (typeof action === "function") {
        const result = await client.openTrayUndo().catch(() => "unavailable" as const);
        if (!active) return;
        if (result === null) setMissingUndo(true);
        writing = false;
        // 原页面的回执只对应本次回读。后到的失效通知或切页将撤下这条提示。
        const current = shown === trusted && !document.hidden;
        const after = await refresh();
        if (current && after && after === trusted && result) action(after, undoFeedback[result]);
        return;
      }
      if (typeof action === "object" && "rules" in action) {
        // 打开菜单有副作用，不能在启动或展开说明时试调用来探测能力。
        rulesInterrupted = false;
        const result = await client.openTrayRules().catch(() => "unavailable" as const);
        if (!active) return;
        if (result === null) setMissingRules(true);
        else if (!document.hidden) {
          // 单条规则变更必发失效通知，可能先于回执替换快照。只认本次命令的明确结果，
          // 不从整体模式推断单项状态。其余回执仍要求发起时的快照未失效。
          const changed = result === "disabled" || result === "enabled" || result === "removed" || result === "session_only";
          const report = changed || shown === trusted;
          afterRules = verified => {
            void client.readTrayRecent(() => active && verified === trusted && !document.hidden).catch(() => {});
            if (report && !rulesInterrupted) action.rules(verified, ruleFeedback[result]);
          };
        }
        writing = false;
        void refresh();
        return;
      }
      if (typeof action !== "string" && "login" in action) {
        const result = await client.setTrayLogin(action.login).catch(() => null);
        if (!active) return;
        // 仅禁用本页异常的登录命令，仍按实际状态回读，其他管理操作不受影响。
        if (result === null) lockLogin(client);
        writing = false;
        const after = await refresh();
        if (after && after === trusted && result) action.receive(after, loginFeedback[result]);
        return;
      }
      if (typeof action !== "string" && "target" in action) {
        const outcome = await client.setTrayHotkeys(action.target).catch(() => "unavailable" as const);
        if (!active) return;
        if (outcome === null || outcome === "restart_required") warn({ client, reason: outcome ?? "legacy" });
        action.receive(outcome);
        writing = false;
        void refresh();
        return;
      }
      // 同一文档、同一操作槽。编组不改变适配授权，受理也不能当作已就绪。
      if (typeof action !== "string") {
        const result = await client.setTrayGroups(action).catch(() => "unavailable" as const);
        if (!active) return;
        if (result === null) setMissingGroups(true);
        else if (result !== "accepted") setGroupNotice(feedback[result]);
        writing = false;
        void refresh();
        return;
      }
      try {
        const result = action === "exclusions" ? await client.openTrayExclusions()
          : action === "exceptions" ? await client.openTrayExceptions()
          : action === "memory" ? await client.setTrayMemory(shown.memory === "off")
          : action === "global" ? await client.setTrayGlobal(shown.mode !== "global")
          : await client.setTrayPaused(shown.mode !== "paused");
        if (!active) return;
        let text = feedback[result];
        if (action === "pause" && result === "cancelled" && shown.mode === "paused") {
          text = "已取消恢复。";
        } else if (action === "exclusions" && result === "restored") {
          text = "已移除长期例外，其他限制仍有效。";
        } else if (action === "exclusions" && result === "empty") {
          text = "例外未变。请先打开目标应用窗口（非最大化状态）后再试。";
        }
        pendingNotice = { text, tone: toneFor(result) };
      } catch {
        if (!active) return;
        blocked = true;
        setReadOnly(true);
        pendingNotice = { text: "", tone: "info" };
      }
      // 事件可能先于回包。只有命令结束后的最新读取才可解锁下一次操作。
      writing = false;
      void refresh();
    };
    void client.watchTrayMode(() => {
      if (active && !writing) {
        setNotice({ text: "", tone: "info" });
        setGroupNotice("");
      }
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
    exceptions: "本次例外…",
    exclusions: mode === "global" ? "长期例外…" : "移除长期例外…",
  };
  function variant(control: Control): string {
    if (control === "reconnect" || control === "pause") return "tray-action tray-action--primary";
    if (control === "global") return mode === "global" ? "tray-action tray-action--caution" : "tray-action tray-action--primary";
    if (control === "memory" && (policy?.memory === "active" || policy?.memory === "paused")) return "tray-action tray-action--caution";
    return "tray-action";
  }
  function activate(control: Control) {
    if (busy || !policy) return;
    if (control === "reconnect") retry(n => n + 1);
    else submit.current?.(policy, control);
  }
  const [kicker, title, hint] = describe(policy, readOnly);
  function button(control: Control) {
    if (!controls.includes(control)) return null;
    return <button key={control} type="button" className={variant(control)} data-tray-control={control}
      aria-disabled={checking} onClick={() => activate(control)}>
      {mode !== "pending" && control === "pause" && <TrayIcon name={resume ? "play" : "pause"} size={16}/>}
      {mode === "pending" ? "读取中…" : labels[control]}
    </button>;
  }
  return <TrayManagement
    mode={mode} title={title} hint={hint} scope={kicker} checking={checking}
    notice={busy && mode !== "pending" ? "正在处理…" : notice.text}
    noticeTone={busy && mode !== "pending" ? "info" : notice.tone}
    hotkeys={{ client, policy, disabled: checking, readOnly,
      warning: keyWarning?.client === client ? keyWarning.reason : undefined,
      submit: action => { if (policy) submit.current?.(policy, action); } }}
    source={{ client, policy, undo: !readOnly && !missingUndo && (mode === "global" || mode === "listed")
      ? { busy, open: report => { if (policy) submit.current?.(policy, report); } } : undefined }}
    rules={{ missing: missingRules, open: rules => {
      if (policy && !missingRules && policy.mode !== "manual") submit.current?.(policy, { rules });
    } }}
    login={{ locked: readOnly || loginLocked === client,
      change: (login, receive) => { if (policy) submit.current?.(policy, { login, receive }); } }}
    groups={{ notice: groupNotice, missing: missingGroups, disabled: checking || readOnly,
      change: target => { if (policy) submit.current?.(policy, target); } }}
    remembered={policy?.memory === "active" || policy?.memory === "paused"}
    actions={{
      status: button("reconnect") ?? button("pause"),
      global: button("global"), memory: button("memory"),
      exceptions: button("exceptions"), exclusions: button("exclusions"),
    }}
  />;
}
