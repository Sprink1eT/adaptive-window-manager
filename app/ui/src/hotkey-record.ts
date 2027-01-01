// 快捷键展示格式化与纯前端物理按键录制（不改后端契约格式）。

const PUNCTUATION_BY_CODE: Record<string, string> = {
  Comma: ",",
  Period: ".",
  Semicolon: ";",
  Quote: "'",
  Equal: "=",
  Slash: "/",
  Minus: "-",
  BracketLeft: "[",
  BracketRight: "]",
};

const VALID_PUNCTUATION = new Set(Object.values(PUNCTUATION_BY_CODE));

const MODIFIER_KEYS = new Set(["Control", "Alt", "Shift", "AltGraph"]);

export type RecordEvent = Pick<KeyboardEvent, "key" | "code" | "ctrlKey" | "altKey" | "shiftKey" | "metaKey">;

export type RecordResult =
  | { kind: "cancel" }
  | { kind: "modifiers"; preview: string }
  | { kind: "captured"; combo: string }
  | { kind: "invalid"; reason: string };

/** 统一展示层键帽格式：将 "Ctrl+Alt+7" 规整为 "Ctrl + Alt + 7"，不改原值传输。 */
export function formatShortcut(value: string): string {
  const parts = value.split("+").map((part) => part.trim()).filter(Boolean);
  return parts.length >= 2 ? parts.join(" + ") : value.trim();
}

function resolveMainKey(code: string, key: string): string | null {
  if (/^Key[A-Z]$/.test(code)) return code.slice(3);
  if (/^Digit[0-9]$/.test(code)) return code.slice(5);
  if (/^F(?:[1-9]|10|11)$/.test(code)) return code;
  if (code in PUNCTUATION_BY_CODE) return PUNCTUATION_BY_CODE[code];
  // 合成事件或无 code 时的兜底映射。
  if (!code && key) {
    if (/^[a-zA-Z]$/.test(key)) return key.toUpperCase();
    if (/^[0-9]$/.test(key)) return key;
    if (/^[fF](?:[1-9]|10|11)$/.test(key)) return key.toUpperCase();
    if (VALID_PUNCTUATION.has(key)) return key;
  }
  return null;
}

/** 将 keydown 事件解析为录制结果；优先使用物理 code，避免输入法或 AltGr 扭曲主键。 */
export function captureHotkeyEvent(event: RecordEvent): RecordResult {
  if (event.key === "Escape") return { kind: "cancel" };
  if (event.metaKey || event.key === "Meta" || event.code === "MetaLeft" || event.code === "MetaRight") {
    return { kind: "invalid", reason: "不支持 Win 键，请使用 Ctrl、Alt、Shift 中的至少两个。" };
  }
  const modifiers: string[] = [];
  if (event.ctrlKey) modifiers.push("Ctrl");
  if (event.altKey) modifiers.push("Alt");
  if (event.shiftKey) modifiers.push("Shift");

  if (MODIFIER_KEYS.has(event.key) || /^(?:Control|Alt|Shift)(?:Left|Right)$/.test(event.code)) {
    return {
      kind: "modifiers",
      preview: modifiers.length > 0 ? `${modifiers.join(" + ")} + …` : "请按下组合键…",
    };
  }

  const main = resolveMainKey(event.code, event.key);
  if (!main) {
    return { kind: "invalid", reason: "该按键暂不支持，请使用字母、数字、常用标点或 F1–F11。" };
  }
  if (modifiers.length < 2) {
    return { kind: "invalid", reason: "请至少同时按下 Ctrl、Alt、Shift 中的两个键。" };
  }
  return { kind: "captured", combo: [...modifiers, main].join("+") };
}
