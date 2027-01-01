import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { captureHotkeyEvent, formatShortcut } from "./hotkey-record";
import { TrayStatus } from "./TrayStatus";
import { TauriIpcClient, type TrayKeys, type TrayPolicy } from "./ipc/real";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
afterEach(() => { cleanup(); vi.restoreAllMocks(); vi.clearAllMocks(); });

function setup(active: TrayKeys | null = ["Ctrl+Alt+7", "Ctrl+Alt+8", "Ctrl+Alt+9"], policy: TrayPolicy = { mode: "manual", memory: "off" }) {
  const client = new TauriIpcClient();
  vi.spyOn(client, "watchTrayMode").mockImplementation(async () => () => undefined);
  vi.spyOn(client, "readTrayPolicy").mockResolvedValue(policy);
  vi.spyOn(client, "readTrayRecent").mockResolvedValue(null);
  vi.spyOn(client, "readTrayExceptionActions").mockResolvedValue(null);
  vi.spyOn(client, "openTrayExceptions").mockResolvedValue("skipped");
  vi.spyOn(client, "setTrayGlobal").mockResolvedValue("cancelled");
  const get = vi.spyOn(client, "readTrayHotkeys").mockResolvedValue({ active, revision: 1, problem: active ? null : "invalid" });
  const save = vi.spyOn(client, "setTrayHotkeys").mockResolvedValue("settled");
  render(<TrayStatus client={client} />);
  return { client, get, save };
}

describe("hotkey-record 纯逻辑", () => {
  it("统一展示层键帽空格格式且不破坏单个词元", () => {
    expect(formatShortcut("Ctrl+Alt+7")).toBe("Ctrl + Alt + 7");
    expect(formatShortcut(" Ctrl + Alt + Shift + J ")).toBe("Ctrl + Alt + Shift + J");
    expect(formatShortcut("已关闭")).toBe("已关闭");
  });

  it("按虚拟键与布局感知语义解析合法组合，避免非 QWERTY 布局错位并拒绝非法按键", () => {
    expect(captureHotkeyEvent({ key: "Escape", code: "Escape", ctrlKey: false, altKey: false, shiftKey: false, metaKey: false }))
      .toEqual({ kind: "cancel" });
    expect(captureHotkeyEvent({ key: "Control", code: "ControlLeft", ctrlKey: true, altKey: true, shiftKey: false, metaKey: false }))
      .toEqual({ kind: "modifiers", preview: "Ctrl + Alt + …" });
    expect(captureHotkeyEvent({ key: "k", code: "KeyK", keyCode: 0x4b, ctrlKey: true, altKey: true, shiftKey: true, metaKey: false }))
      .toEqual({ kind: "captured", combo: "Ctrl+Alt+Shift+K" });
    // 德语 QWERTZ 按 Ctrl+Alt+Z：物理 code 是 KeyY，但布局键与 Windows 虚拟键均为 Z (0x5A)
    expect(captureHotkeyEvent({ key: "z", code: "KeyY", keyCode: 0x5a, ctrlKey: true, altKey: true, shiftKey: false, metaKey: false }))
      .toEqual({ kind: "captured", combo: "Ctrl+Alt+Z" });
    expect(captureHotkeyEvent({ key: "z", code: "KeyY", ctrlKey: true, altKey: true, shiftKey: false, metaKey: false }))
      .toEqual({ kind: "captured", combo: "Ctrl+Alt+Z" });
    // 法语 AZERTY 按 Ctrl+Alt+A：物理 code 是 KeyQ，虚拟键为 A (0x41)
    expect(captureHotkeyEvent({ key: "a", code: "KeyQ", keyCode: 0x41, ctrlKey: true, altKey: true, shiftKey: false, metaKey: false }))
      .toEqual({ kind: "captured", combo: "Ctrl+Alt+A" });
    // AltGr 产生特殊字符时仍按 Windows 虚拟键（VK_Q = 0x51）匹配 RegisterHotKey
    expect(captureHotkeyEvent({ key: "@", code: "KeyQ", keyCode: 0x51, ctrlKey: true, altKey: true, shiftKey: false, metaKey: false }))
      .toEqual({ kind: "captured", combo: "Ctrl+Alt+Q" });
    // Shift 改写数字行字符时识别为对应数字键
    expect(captureHotkeyEvent({ key: "&", code: "Digit7", keyCode: 0x37, ctrlKey: true, altKey: false, shiftKey: true, metaKey: false }))
      .toEqual({ kind: "captured", combo: "Ctrl+Shift+7" });
    expect(captureHotkeyEvent({ key: ",", code: "Comma", keyCode: 0xbc, ctrlKey: true, altKey: true, shiftKey: false, metaKey: false }))
      .toEqual({ kind: "captured", combo: "Ctrl+Alt+," });
    expect(captureHotkeyEvent({ key: "F11", code: "F11", keyCode: 0x7a, ctrlKey: true, altKey: false, shiftKey: true, metaKey: false }))
      .toEqual({ kind: "captured", combo: "Ctrl+Shift+F11" });
    // 不支持的按键与输入法拦截
    expect(captureHotkeyEvent({ key: "k", code: "KeyK", keyCode: 0x4b, ctrlKey: true, altKey: false, shiftKey: false, metaKey: false }).kind)
      .toBe("invalid");
    expect(captureHotkeyEvent({ key: "F12", code: "F12", keyCode: 0x7b, ctrlKey: true, altKey: true, shiftKey: false, metaKey: false }).kind)
      .toBe("invalid");
    expect(captureHotkeyEvent({ key: "k", code: "KeyK", keyCode: 0x4b, ctrlKey: true, altKey: true, shiftKey: false, metaKey: true }).kind)
      .toBe("invalid");
    expect(captureHotkeyEvent({ key: "Process", code: "KeyK", keyCode: 0xe5, ctrlKey: true, altKey: true, shiftKey: false, metaKey: false }).kind)
      .toBe("invalid");
    // 无虚拟键码且 event.key 非法字符时，不得拿物理 Key* 冒充字母虚拟键
    expect(captureHotkeyEvent({ key: "Dead", code: "KeyY", ctrlKey: true, altKey: true, shiftKey: false, metaKey: false }).kind)
      .toBe("invalid");
  });
});

describe("管理页质感与快捷键录制交互", () => {
  it("支持按键录制、拒绝非法按键、Esc 取消与 Tab 退出录制", async () => {
    const { get, save } = setup();
    await screen.findByText("当前不会自动调整新窗口，可先用快捷键手动试调。");
    expect(document.querySelector(".tray-recent h2")?.textContent).toContain("最近一次自动评估");

    fireEvent.click(screen.getByRole("button", { name: "快捷键" }));
    await screen.findByText("当前组合已生效。");

    const recordBtn = screen.getByRole("button", { name: "录制「试调当前窗」快捷键" });
    const trialInput = screen.getByRole<HTMLInputElement>("textbox", { name: "试调当前窗" });
    fireEvent.click(recordBtn);
    expect(recordBtn.getAttribute("aria-pressed")).toBe("true");
    expect(document.activeElement).toBe(trialInput);

    // 仅按修饰键时展示实时预览
    fireEvent.keyDown(trialInput, { key: "Control", code: "ControlLeft", ctrlKey: true, altKey: true });
    expect(screen.getByText("Ctrl + Alt + …")).toBeTruthy();

    // 不支持的单修饰键停留在录制态并提示原因
    fireEvent.keyDown(trialInput, { key: "k", code: "KeyK", ctrlKey: true });
    expect(screen.getByText(/至少同时按下/)).toBeTruthy();
    expect(trialInput.getAttribute("data-recording")).toBe("true");

    // 合法物理组合立即录入并退出录制态
    fireEvent.keyDown(trialInput, { key: "k", code: "KeyK", ctrlKey: true, altKey: true, shiftKey: true });
    expect(trialInput.value).toBe("Ctrl+Alt+Shift+K");
    expect(trialInput.getAttribute("data-recording")).toBeNull();

    // 切换到首页时导航显示未保存圆点，且按钮无障碍名仍为「快捷键」
    fireEvent.click(screen.getByRole("button", { name: "首页" }));
    const keysNav = screen.getByRole("button", { name: "快捷键" });
    expect(keysNav.getAttribute("data-unsaved")).toBe("true");
    expect(keysNav.querySelector(".tray-nav-dot")).toBeTruthy();

    // 返回快捷键页，等待快照加载后再次进入录制并按 Esc 取消，保留原草稿
    fireEvent.click(keysNav);
    await screen.findByText("更改尚未保存。");
    const trialAgain = screen.getByRole<HTMLInputElement>("textbox", { name: "试调当前窗" });
    fireEvent.click(screen.getByRole("button", { name: "录制「试调当前窗」快捷键" }));
    fireEvent.keyDown(trialAgain, { key: "Escape", code: "Escape" });
    expect(trialAgain.value).toBe("Ctrl+Alt+Shift+K");
    expect(trialAgain.getAttribute("data-recording")).toBeNull();

    // 按 Tab 退出录制，不锁死键盘焦点
    fireEvent.click(screen.getByRole("button", { name: "录制「试调当前窗」快捷键" }));
    fireEvent.keyDown(trialAgain, { key: "Tab", code: "Tab" });
    expect(trialAgain.getAttribute("data-recording")).toBeNull();

    // 保存后清除未保存标记
    get.mockResolvedValue({ active: ["Ctrl+Alt+Shift+K", "Ctrl+Alt+8", "Ctrl+Alt+9"], revision: 2, problem: null });
    fireEvent.click(screen.getByRole("button", { name: "保存并启用" }));
    await screen.findByText("已保存并启用。");
    expect(save).toHaveBeenCalledWith({
      bindings: ["Ctrl+Alt+Shift+K", "Ctrl+Alt+8", "Ctrl+Alt+9"],
      revision: 1,
    });
    expect(screen.getByRole("button", { name: "快捷键" }).getAttribute("data-unsaved")).toBeNull();
  });

  it("按钮区分主/谨慎样式，提示条按语义设置 data-tone", async () => {
    setup(["Ctrl+Alt+7", "Ctrl+Alt+8", "Ctrl+Alt+9"], { mode: "global", memory: "active" });
    const pause = await screen.findByRole("button", { name: "暂停自动适配" });
    expect(pause.className).toContain("tray-action--primary");

    fireEvent.click(screen.getByRole("button", { name: "本次例外…" }));
    const success = await screen.findByText("本次运行将跳过这款应用。");
    expect(success.getAttribute("data-tone")).toBe("success");

    fireEvent.click(screen.getByRole("button", { name: "自动适配" }));
    const revoke = screen.getByRole("button", { name: "撤回全局授权" });
    expect(revoke.className).toContain("tray-action--caution");
  });
});
