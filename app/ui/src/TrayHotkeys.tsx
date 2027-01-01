import { useEffect, useRef, useState, type KeyboardEvent as ReactKeyboardEvent, type ReactNode } from "react";
import type { HotkeyOutcome, HotkeyTarget, TauriIpcClient, TrayHotkeys as Snapshot, TrayKeys, TrayMode } from "./ipc/real";
import { captureHotkeyEvent, formatShortcut } from "./hotkey-record";
import { TrayIcon } from "./TrayIcon";
import "./hotkeys.css";

export type HotkeySubmission = { target: HotkeyTarget; receive(result: HotkeyOutcome | null): void };
export type HotkeyPage = {
  client: Pick<TauriIpcClient, "readTrayHotkeys">;
  policy: { mode: TrayMode; memory: string } | null;
  disabled: boolean;
  readOnly: boolean;
  warning?: "legacy" | "restart_required";
  submit(action: HotkeySubmission): void;
};
type Keys = [string, string, string];
type Trial = "on" | "off" | "";
export type KeyDraft = { client: HotkeyPage["client"]; revision: number; bindings: Keys; trial: Trial };
function differs(keys: Keys, trial: Trial, active: Keys, state: Trial) {
  return trial !== state || keys.some((value, i) => (i !== 0 || trial !== "off") && value !== active[i]);
}
type Editor = HotkeyPage & {
  draft?: KeyDraft;
  edit(value?: KeyDraft): void;
  guide: ReactNode;
};

// 草稿属于编辑者，不是当前绑定。通知只使已读快照失效，不能覆盖尚未保存的输入。
export function TrayHotkeys({ client, policy, disabled, readOnly, warning, submit, draft, edit, guide }: Editor) {
  const [reply, setReply] = useState<{ policy: object; value: Snapshot | null }>();
  const [receipt, setReceipt] = useState<{ client: object; revision: number; trial: Trial; result: HotkeyOutcome | null }>();
  const legacy = policy?.memory === "legacy" || warning === "legacy";
  const offline = readOnly || policy?.mode === "unavailable";
  useEffect(() => {
    if (offline || document.hidden) setReceipt(undefined);
    if (!policy || legacy || offline || document.hidden) return;
    let current = true;
    const accept = (value: Snapshot | null) => {
      if (current && !document.hidden) setReply({ policy, value });
    };
    void client.readTrayHotkeys().then(accept, () => accept({ active: null, revision: null, problem: "unavailable" }));
    return () => { current = false; };
  }, [client, policy, legacy, offline]);

  const snapshot = reply?.policy === policy ? reply.value : undefined;
  const restart = warning === "restart_required" || snapshot?.problem === "restart_required";
  const alert = restart && <p className="key-warning" role="alert">{feedback.restart_required}</p>;
  if (legacy || snapshot === null) return <>{alert}{guide}</>;
  if (offline || snapshot?.revision === null) {
    const hint = offline ? "连接异常，请到首页重新连接。" : "暂时无法读取，请重新打开快捷键页查看。";
    return <><h1>快捷键</h1><p role="status">{restart ? feedback.restart_required : hint}</p></>;
  }
  const revision = snapshot?.revision;
  const active = snapshot?.active;
  const state: Trial = !active ? "" : typeof active[0] === "string" ? "on" : "off";
  const current: Keys = active ? [typeof active[0] === "string" ? active[0] : "", active[1], active[2]] : ["", "", ""];
  const local = draft?.client === client ? draft : undefined;
  const fields = local?.bindings ?? current;
  const trial = local?.trial ?? state;
  const dirty = differs(fields, trial, current, state);
  const stale = !!(dirty && local && revision && local.revision !== revision);
  const replyCode = receipt?.client === client && revision && (revision === receipt.revision ||
    (revision === receipt.revision + 1 && receipt.result === "settled")) ? receipt.result ?? undefined : undefined;
  const result = replyCode === "settled" && state !== receipt?.trial ? "unavailable" : replyCode;
  function change(bindings: Keys, selected?: Trial) {
    if (!revision || disabled || restart) return;
    setReceipt(undefined);
    // 其他入口关闭了试调，核对旧草稿或单改另两键不能顺带重开。
    const choice = selected ?? (stale ? state : trial);
    edit(differs(bindings, choice, current, state) ? { bindings, trial: choice, revision, client } : undefined);
  }
  function save() {
    if (!revision || disabled || restart || !local || !dirty) return;
    if (stale) return change(local.bindings);
    if (!trial || (trial === "on" && !fields[0].trim())) return;
    const bindings: TrayKeys = trial === "off" ? [{ disabled: true }, fields[1], fields[2]] : fields;
    submit({ target: { bindings, revision }, receive: outcome => {
      if (outcome === "settled") edit(undefined);
      if (!document.hidden) setReceipt({ client, revision, trial, result: outcome });
    } });
  }
  return <HotkeyEditor {...{ current, state, trial, draft: fields, dirty, result, stale, change, save, alert }}
    problem={snapshot?.problem} waiting={disabled || !revision}/>;
}

const presets: Keys[] = [
  ["Ctrl+Alt+7", "Ctrl+Alt+8", "Ctrl+Alt+9"],
  ["Ctrl+Alt+Shift+J", "Ctrl+Alt+Shift+K", "Ctrl+Alt+Shift+L"],
];
const labels = [
  ["试调当前窗", "无需先添加应用", "fit"],
  ["添加应用", "确认后单独适配此应用", "apps"],
  ["撤销本窗", "还原当前窗口的调整", "undo"],
] as const;
const feedback = {
  settled: "已保存并启用。",
  rejected: "组合被占用或系统拒绝，未更改。",
  invalid: "组合无效或重复，未更改。",
  failed: "未能保存，原设置未变。",
  conflict: "设置已变化或正忙，请重新查看。",
  unavailable: "无法确认保存结果，请核对当前组合。",
  restart_required: "快捷键未完全释放，请重启适窗。",
};

// 只比较草稿中能确认等价的组合。其他写法、系统占用及最终校验仍交给原生端。
function comparableKey(value: string) {
  if (/[^ -~]/.test(value)) return;
  const parts = value.toLowerCase().split("+").map(part => part.trim().replace(/^control$/, "ctrl"));
  const modifiers = parts.filter(part => ["ctrl", "alt", "shift"].includes(part));
  if (modifiers.length < 2 || new Set(modifiers).size !== modifiers.length || parts.length !== modifiers.length + 1) return;
  const key = parts.find(part => !modifiers.includes(part));
  if (key && /^(?:[a-z0-9,.;'=/-]|\[|\]|f(?:[1-9]|10|11))$/.test(key)) return parts.sort().join("+");
}

// 编组选窗独占此组合。兼容原生解析的左右修饰键别名，仅提示，不参与保存校验。
function usesGroupKey(value: string) {
  // 与 Rust str::trim 的 Unicode 空白集合一致，不能把 BOM 当成空格忽略。
  const parts = value.split("+").map(part => part.replace(/^\p{White_Space}+|\p{White_Space}+$/gu, ""));
  return parts.length === 3 && parts.some(part => /^g$/i.test(part))
    && parts.some(part => /^[lr]?(ctrl|control)$/i.test(part))
    && parts.some(part => /^([lr]?alt|[lr]menu)$/i.test(part));
}

type Props = {
  current: Keys; state: Trial; trial: Trial; draft: Keys; dirty: boolean; waiting: boolean;
  result?: keyof typeof feedback; problem?: Snapshot["problem"];
  change: (value: Keys, choice?: Trial) => void; save: () => void; stale: boolean; alert: ReactNode;
};
function HotkeyEditor({ current, state, trial, draft, dirty, waiting, result, change, save, stale, alert, problem }: Props) {
  const status = useRef<HTMLParagraphElement>(null);
  const selector = useRef<HTMLSelectElement>(null);
  const inputs = useRef<(HTMLInputElement | null)[]>([]);
  const [recording, setRecording] = useState<number | null>(null);
  const [recordNote, setRecordNote] = useState("");
  const locked = waiting || !!alert;
  const activeRecord = locked || (recording === 0 && trial === "off") ? null : recording;

  function stopRecord() {
    setRecording(null);
    setRecordNote("");
  }
  function editField(index: number, value: string) {
    const next: Keys = [...draft];
    next[index] = value;
    change(next);
  }
  function toggleRecord(index: number) {
    if (locked || (index === 0 && trial === "off")) return;
    if (activeRecord === index) {
      stopRecord();
      return;
    }
    setRecording(index);
    setRecordNote("请按下组合键，按 Esc 取消。");
    inputs.current[index]?.focus();
  }
  function onRecordKeyDown(index: number, event: ReactKeyboardEvent<HTMLInputElement>) {
    if (activeRecord !== index) return;
    if (event.key === "Tab") {
      stopRecord();
      return;
    }
    event.preventDefault();
    const outcome = captureHotkeyEvent(event.nativeEvent);
    if (outcome.kind === "cancel") {
      stopRecord();
      return;
    }
    if (outcome.kind === "modifiers") {
      setRecordNote(outcome.preview);
      return;
    }
    if (outcome.kind === "invalid") {
      setRecordNote(outcome.reason);
      return;
    }
    editField(index, outcome.combo);
    stopRecord();
  }

  const text = (index: number) => index === 0 && trial === "off" ? "" : draft[index];
  const groupKeys = labels.filter((_, i) => !waiting && usesGroupKey(text(i))).map(([name]) => name);
  const codes = labels.map((_, i) => comparableKey(text(i)));
  const repeated = labels.filter((_, i) => codes[i] && codes.indexOf(codes[i]) !== codes.lastIndexOf(codes[i]))
    .map(([name]) => name);
  const duplicate = !waiting && dirty && repeated.length > 0;
  const incomplete = !trial || (trial === "on" && !draft[0].trim());
  const message = waiting ? "读取中…"
    : activeRecord !== null && recordNote ? recordNote
    : duplicate ? repeated.join("、") + "的组合重复，请分别设置。"
    : stale ? "当前组合已变，请核对草稿。"
    : result === "settled" && state === "off" ? "已保存，试调快捷键已关闭。"
    : result && result !== "restart_required" ? feedback[result]
    : dirty ? "更改尚未保存。"
    : !state ? "尚无生效的快捷键。"
    : alert ? ""
    : "当前组合已生效。";
  return <section className="tray-keys">
    <div className="key-toolbar">
      <h1>快捷键</h1>
      <div className="tray-actions" role="group" aria-label="填入预设">
        {presets.map((keys, i) => <button type="button" className="tray-action"
          aria-pressed={!differs(keys, trial, draft, trial)} key={keys[0]}
          disabled={locked} onClick={() => { stopRecord(); change(keys); }}>{i ? "字母区" : "数字行"}</button>)}
      </div>
    </div>
    {alert}
    <p id="key-help">{result === "invalid"
      ? "从 Ctrl、Alt、Shift 选至少两个，再加字母、数字、常用标点或 F1–F11。"
      : !state && !waiting ? (problem === "invalid" ? "配置损坏" : problem === "failed" ? "配置读取失败" : "快捷键被占用或注册失败")
        + "。请明确选择试调开关并核对组合。"
      : "选择预设、点「录制」直接按键，或手动输入组合，保存后生效。"}</p>
    {groupKeys.length > 0 && <p id="group-key-hint" className="key-warning" role="status">
      {groupKeys.join("、")}与编组选窗共用 Ctrl + Alt + G，无法同时启用。
    </p>}
    <div className="tray-sheet">
      {labels.map(([name, hint, icon], i) => {
        const changed = i === 0 ? trial !== state || (trial !== "off" && draft[i] !== current[i]) : draft[i] !== current[i];
        const off = i === 0 && trial === "off";
        const original = i === 0 && state === "off" ? "已关闭" : formatShortcut(current[i]);
        const invalid = duplicate && repeated.includes(name);
        const isRecording = activeRecord === i;
        return <div key={name} className="key-field">
          <TrayIcon name={icon}/>
          <div>
            <div className="key-label">
              <label htmlFor={"key-" + i}>{name}</label>
              {i === 0 && <select ref={selector} aria-label="试调快捷键" value={trial} disabled={locked}
                onChange={e => { stopRecord(); change(draft, e.target.value === "on" ? "on" : "off"); }}>
                {!trial && <option value="" disabled>请选择</option>}
                <option value="on">开启</option>
                <option value="off">关闭</option>
              </select>}
              {changed && state && !locked && !stale &&
                <button type="button" aria-label={`还原「${name}」的快捷键草稿`} aria-describedby={"was-" + i}
                  onClick={() => {
                    stopRecord();
                    if (i === 0) change([current[0], draft[1], draft[2]], state);
                    else editField(i, current[i]);
                    if (i === 0 && (state === "off" || off)) selector.current?.focus();
                    else inputs.current[i]?.focus();
                  }}>还原</button>}
            </div>
            <small id={"was-" + i}>{changed && !waiting ? state ? "当前 " + original : "尚未启用"
              : off ? "不影响自动适配" : hint}</small>
          </div>
          <div className="key-input-group">
            <input id={"key-" + i} ref={node => { inputs.current[i] = node; }} aria-invalid={invalid || undefined}
              aria-describedby={"was-" + i + (invalid ? " key-status" : " key-help") +
                (groupKeys.includes(name) ? " group-key-hint" : "")}
              data-recording={isRecording || undefined}
              type="text" autoComplete="off" autoCorrect="off" spellCheck={false} maxLength={78}
              disabled={off}
              placeholder={isRecording ? (recordNote || "请按下组合键…") : off ? "不注册" : !i && trial === "on" ? "请选择预设、录制或输入" : undefined}
              readOnly={locked || isRecording}
              value={isRecording ? "" : text(i)}
              onKeyDown={event => onRecordKeyDown(i, event)}
              onBlur={() => { if (isRecording) stopRecord(); }}
              onChange={event => { if (!isRecording) editField(i, event.target.value); }}/>
            <button type="button" className="tray-action key-record"
              aria-label={isRecording ? `取消录制「${name}」快捷键` : `录制「${name}」快捷键`}
              aria-pressed={isRecording}
              disabled={locked || off}
              onMouseDown={event => { if (isRecording) event.preventDefault(); }}
              onClick={() => toggleRecord(i)}>{isRecording ? "取消" : "录制"}</button>
          </div>
        </div>;
      })}
    </div>
    <div className="key-bar">
      <p ref={status} tabIndex={-1} role="status" id="key-status" data-result={waiting ? undefined : duplicate ? "invalid" : result}>
        {stale && duplicate && "当前组合已变。"}{message}
      </p>
      <div className="tray-actions">
        <button type="button" className="tray-action" disabled={locked || !dirty}
          onClick={() => { stopRecord(); status.current?.focus(); change(current, state); }}>取消更改</button>
        <button type="button" className="tray-action" disabled={locked || !dirty || (!stale && (incomplete || duplicate))}
          onClick={() => { stopRecord(); status.current?.focus(); save(); }}>{stale ? "核对草稿" : trial === "off" ? "保存更改" : "保存并启用"}</button>
      </div>
    </div>
  </section>;
}
