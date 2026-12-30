import { useEffect, useRef, useState, type ReactNode } from "react";
import type { HotkeyOutcome, HotkeyTarget, TauriIpcClient, TrayHotkeys as Snapshot, TrayKeys as Keys, TrayMode } from "./ipc/real";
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
export type KeyDraft = HotkeyTarget & { client: HotkeyPage["client"] };
type Editor = HotkeyPage & {
  draft?: KeyDraft;
  edit(value?: KeyDraft): void;
  guide: ReactNode;
};

// 草稿属于编辑者，不是当前绑定。通知只使已读快照失效，不能覆盖尚未保存的输入。
export function TrayHotkeys({ client, policy, disabled, readOnly, warning, submit, draft, edit, guide }: Editor) {
  const [reply, setReply] = useState<{ policy: object; value: Snapshot | null }>();
  const [receipt, setReceipt] = useState<{ client: object; revision: number; result: HotkeyOutcome | null }>();
  const legacy = policy?.memory === "legacy" || warning === "legacy";
  const offline = readOnly || policy?.mode === "unavailable";
  useEffect(() => {
    if (offline || document.hidden) setReceipt(undefined);
    if (!policy || legacy || offline || document.hidden) return;
    let current = true;
    const accept = (value: Snapshot | null) => {
      if (current && !document.hidden) setReply({ policy, value });
    };
    void client.readTrayHotkeys().then(accept, () => accept({ active: null, revision: null }));
    return () => { current = false; };
  }, [client, policy, legacy, offline]);

  const snapshot = reply?.policy === policy ? reply.value : undefined;
  const restart = warning === "restart_required";
  const alert = restart && <p className="key-warning" role="alert">{feedback.restart_required}</p>;
  if (legacy || snapshot === null) return <>{alert}{guide}</>;
  if (offline || snapshot?.revision === null) {
    const hint = offline ? "连接异常，请到首页重新连接。" : "暂时无法读取，请重新打开快捷键页核对。";
    return <><h1>快捷键</h1><p role="status">{warning ? feedback[warning] : hint}</p></>;
  }
  const revision = snapshot?.revision;
  const active = snapshot?.active ?? null;
  const local = draft?.client === client ? draft : undefined;
  const fields = local?.bindings ?? active ?? ["", "", ""];
  const stale = !!(local && revision && local.revision !== revision && fields.some((v, i) => v !== active?.[i]));
  const result = receipt?.client === client && revision && (revision === receipt.revision ||
    (revision === receipt.revision + 1 && receipt.result === "settled")) ? receipt.result ?? undefined : undefined;
  function change(bindings: Keys) {
    if (!revision || disabled) return;
    setReceipt(undefined);
    edit(bindings.some((v, i) => v !== (active?.[i] ?? "")) ? { bindings, revision, client } : undefined);
  }
  function save() {
    if (!revision || disabled || !local) return;
    if (stale) return change(local.bindings);
    submit({ target: { bindings: local.bindings, revision }, receive: outcome => {
      if (outcome === "settled") edit(undefined);
      if (!document.hidden) setReceipt({ client, revision, result: outcome });
    } });
  }
  return <HotkeyEditor {...{ active, draft: fields, result, stale, change, save, alert }} waiting={disabled || !revision}/>;
}

const presets: Keys[] = [
  ["Ctrl+Alt+7", "Ctrl+Alt+8", "Ctrl+Alt+9"],
  ["Ctrl+Alt+Shift+J", "Ctrl+Alt+Shift+K", "Ctrl+Alt+Shift+L"],
];
const labels = [
  ["试调当前窗", "无需先添加应用", "fit"],
  ["添加应用", "确认后单独适配此应用", "panel"],
  ["撤销本窗", "还原当前窗口的调整", "undo"],
] as const;
const feedback = {
  settled: "已保存并启用。",
  rejected: "组合被占用或系统拒绝，未更改。",
  invalid: "组合无效或重复，未更改。",
  failed: "未能保存，原设置未变。",
  conflict: "设置已变化或正忙，请重新核对。",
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
  active: Keys | null; draft: Keys; waiting: boolean; result?: keyof typeof feedback;
  change: (value: Keys) => void; save: () => void; stale: boolean; alert: ReactNode;
};
function HotkeyEditor({ active, draft, waiting, result, change, save, stale, alert }: Props) {
  const inputs = useRef<(HTMLInputElement | null)[]>([]);
  function editField(index: number, value: string) {
    const next: Keys = [...draft];
    next[index] = value;
    change(next);
  }
  const dirty = draft.some((v, i) => v !== (active?.[i] ?? ""));
  const groupKeys = labels.filter((_, i) => !waiting && usesGroupKey(draft[i])).map(([name]) => name);
  const codes = draft.map(comparableKey);
  const repeated = labels.filter((_, i) => codes[i] && codes.indexOf(codes[i]) !== codes.lastIndexOf(codes[i]))
    .map(([name]) => name);
  const duplicate = !waiting && dirty && repeated.length > 0;
  const message = waiting ? "正在核对…" : duplicate ? repeated.join("、") + "的组合重复，请分别设置。" :
    stale ? "当前组合已变，请核对草稿。" :
    result && result !== "restart_required" ? feedback[result] : dirty ? "更改尚未保存。" :
    !active ? "尚无生效的快捷键。" : alert ? "" : "当前组合已生效。";
  return <section className="tray-keys">
    <div className="key-toolbar">
      <h1>快捷键</h1>
      <div className="tray-actions" role="group" aria-label="填入预设">
        {presets.map((keys, i) => <button type="button" className="tray-action"
          aria-pressed={keys.every((k, j) => k === draft[j])} key={keys[0]}
          disabled={waiting} onClick={() => change(keys)}>{i ? "字母区" : "数字行"}</button>)}
      </div>
    </div>
    {alert}
    <p id="key-help">{result === "invalid"
      ? "从 Ctrl、Alt、Shift 选至少两个，再加字母、数字、常用标点或 F1–F11。"
      : "选择预设或直接输入组合，保存后生效。"}</p>
    {groupKeys.length > 0 && <p id="group-key-hint" className="key-warning" role="status">
      {groupKeys.join("、")}与编组选窗共用 Ctrl + Alt + G，无法同时启用。
    </p>}
    <div className="tray-sheet">
      {labels.map(([name, hint, icon], i) => {
        const changed = draft[i] !== (active?.[i] ?? "");
        const invalid = duplicate && repeated.includes(name);
        return <div key={name} className="key-field">
          <TrayIcon name={icon}/>
          <div>
            <div className="key-label">
              <label htmlFor={"key-" + i}>{name}</label>
              {changed && active && !waiting && !stale && !alert &&
                <button type="button" aria-label={`还原「${name}」的快捷键草稿`} aria-describedby={"was-" + i}
                  onClick={() => {
                    editField(i, active[i]);
                    inputs.current[i]?.focus();
                  }}>还原</button>}
            </div>
            <small id={"was-" + i}>{changed && !waiting ? active ? "当前 " + active[i] : "尚未启用" : hint}</small>
          </div>
          <input id={"key-" + i} ref={node => { inputs.current[i] = node; }} aria-invalid={invalid || undefined}
            aria-describedby={"was-" + i + (invalid ? " key-status" : " key-help") +
              (groupKeys.includes(name) ? " group-key-hint" : "")}
            type="text" autoComplete="off" autoCorrect="off" spellCheck={false} maxLength={78}
            readOnly={waiting} value={draft[i]} onChange={event => editField(i, event.target.value)}/>
        </div>;
      })}
    </div>
    <div className="key-bar">
      <p role="status" id="key-status" data-result={waiting ? undefined : duplicate ? "invalid" : result}>
        {stale && duplicate && "当前组合已变。"}{message}
      </p>
      <div className="tray-actions">
        <button type="button" className="tray-action" disabled={waiting || !dirty}
          onClick={() => change(active ?? ["", "", ""])}>取消更改</button>
        <button type="button" className="tray-action" disabled={waiting || !dirty || (duplicate && !stale)}
          onClick={save}>{stale ? "核对草稿" : "保存并启用"}</button>
      </div>
    </div>
  </section>;
}
