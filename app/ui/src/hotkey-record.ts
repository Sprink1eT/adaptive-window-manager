// 快捷键展示格式化与纯前端按键录制（与后端 wm-core/wm-win 的 Windows 虚拟键语义一致）。

// 与 wm-core/src/hotkey/tables.rs 的 SAFE_PUNCT_LABELS / 字母 / 数字 / F1-F11 虚拟键一一对应。
const SAFE_PUNCT_BY_VK: Record<number, string> = {
  0xba: ";",
  0xbb: "=",
  0xbc: ",",
  0xbd: "-",
  0xbe: ".",
  0xbf: "/",
  0xdb: "[",
  0xdd: "]",
  0xde: "'",
};

const VALID_PUNCTUATION = new Set(Object.values(SAFE_PUNCT_BY_VK));
const MODIFIER_KEYS = new Set(["Control", "Alt", "Shift", "AltGraph"]);
const MODIFIER_VKS = new Set([0x10, 0x11, 0x12, 0xa0, 0xa1, 0xa2, 0xa3, 0xa4, 0xa5]);
const META_VKS = new Set([0x5b, 0x5c]);
const VK_PROCESSKEY = 0xe5;

export type RecordEvent = Pick<KeyboardEvent, "key" | "code" | "ctrlKey" | "altKey" | "shiftKey" | "metaKey"> & {
  keyCode?: number;
};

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

function resolveFromVk(vk: number): string | null {
  if (vk >= 0x41 && vk <= 0x5a) return String.fromCharCode(vk);
  if (vk >= 0x30 && vk <= 0x39) return String.fromCharCode(vk);
  if (vk >= 0x70 && vk <= 0x7a) return `F${vk - 0x6f}`;
  return SAFE_PUNCT_BY_VK[vk] ?? null;
}

function resolveFromLayoutKey(key: string, code: string): string | null {
  if (key) {
    if (/^[a-zA-Z]$/.test(key)) return key.toUpperCase();
    if (/^[0-9]$/.test(key)) return key;
    if (/^[fF](?:[1-9]|10|11)$/.test(key)) return key.toUpperCase();
    if (VALID_PUNCTUATION.has(key)) return key;
  }
  // 无虚拟键码且主键被 Shift 改写时，仅对与布局无关的数字行和功能键兜底，绝不用物理 Key* 冒充字母虚拟键。
  if (/^Digit[0-9]$/.test(code)) return code.slice(5);
  if (/^F(?:[1-9]|10|11)$/.test(code)) return code;
  return null;
}

/**
 * 将 keydown 事件解析为与后端 RegisterHotKey 一致的虚拟键组合。
 * 在 Windows WebView2 中，KeyboardEvent.keyCode 对应 WM_KEYDOWN 的虚拟键码，
 * 优先使用它可确保德语 QWERTZ、法语 AZERTY、Shift 组合及 AltGr 下录制结果与系统注册完全一致；
 * 未提供 keyCode 时退回布局感知的 event.key，不用物理 Key* 覆盖字母语义。
 */
export function captureHotkeyEvent(event: RecordEvent): RecordResult {
  const vk = typeof event.keyCode === "number" ? event.keyCode : 0;
  if (event.key === "Escape" || vk === 0x1b) return { kind: "cancel" };
  if (
    event.metaKey ||
    event.key === "Meta" ||
    event.code === "MetaLeft" ||
    event.code === "MetaRight" ||
    META_VKS.has(vk)
  ) {
    return { kind: "invalid", reason: "不支持 Win 键，请使用 Ctrl、Alt、Shift 中的至少两个。" };
  }
  const modifiers: string[] = [];
  if (event.ctrlKey) modifiers.push("Ctrl");
  if (event.altKey) modifiers.push("Alt");
  if (event.shiftKey) modifiers.push("Shift");

  if (
    MODIFIER_KEYS.has(event.key) ||
    MODIFIER_VKS.has(vk) ||
    /^(?:Control|Alt|Shift)(?:Left|Right)$/.test(event.code)
  ) {
    return {
      kind: "modifiers",
      preview: modifiers.length > 0 ? `${modifiers.join(" + ")} + …` : "请按下组合键…",
    };
  }

  if (event.key === "Process" || vk === VK_PROCESSKEY) {
    return { kind: "invalid", reason: "输入法正在拦截按键，请切换到英文输入法后录制，或直接手动输入。" };
  }

  const main = vk > 0 ? resolveFromVk(vk) : resolveFromLayoutKey(event.key, event.code);
  if (!main) {
    return { kind: "invalid", reason: "该按键暂不支持，请使用字母、数字、常用标点或 F1–F11。" };
  }
  if (modifiers.length < 2) {
    return { kind: "invalid", reason: "请至少同时按下 Ctrl、Alt、Shift 中的两个键。" };
  }
  return { kind: "captured", combo: [...modifiers, main].join("+") };
}
