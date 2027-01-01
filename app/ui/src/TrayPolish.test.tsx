import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { formatShortcut } from "./TrayHotkeys";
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

describe("快捷键展示格式化", () => {
  it("统一展示层键帽空格格式且不破坏单个词元", () => {
    expect(formatShortcut("Ctrl+Alt+7")).toBe("Ctrl + Alt + 7");
    expect(formatShortcut(" Ctrl + Alt + Shift + J ")).toBe("Ctrl + Alt + Shift + J");
    expect(formatShortcut("已关闭")).toBe("已关闭");
  });
});

describe("管理页质感、未保存草稿提示与语义按钮", () => {
  it("保留最近一次自动评估折页层次，修改快捷键后导航显示未保存提示点并在保存后清除", async () => {
    const { get, save } = setup();
    await screen.findByText("当前不会自动调整新窗口，可先用快捷键手动试调。");
    expect(document.querySelector(".tray-recent h2")?.textContent).toContain("最近一次自动评估");

    fireEvent.click(screen.getByRole("button", { name: "快捷键" }));
    await screen.findByText("当前组合已生效。");

    const trialInput = screen.getByRole<HTMLInputElement>("textbox", { name: "试调当前窗" });
    fireEvent.change(trialInput, { target: { value: "Ctrl+Alt+Shift+K" } });
    expect(trialInput.value).toBe("Ctrl+Alt+Shift+K");

    // 切换到首页时导航显示未保存圆点，且按钮无障碍名仍为「快捷键」
    fireEvent.click(screen.getByRole("button", { name: "首页" }));
    const keysNav = screen.getByRole("button", { name: "快捷键" });
    expect(keysNav.getAttribute("data-unsaved")).toBe("true");
    expect(keysNav.querySelector(".tray-nav-dot")).toBeTruthy();

    // 返回快捷键页，保留草稿并完成保存
    fireEvent.click(keysNav);
    await screen.findByText("更改尚未保存。");
    expect(screen.getByRole<HTMLInputElement>("textbox", { name: "试调当前窗" }).value).toBe("Ctrl+Alt+Shift+K");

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
