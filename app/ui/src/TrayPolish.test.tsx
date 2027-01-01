import { readFileSync } from "node:fs";
import { join } from "node:path";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { tokens } from "../tokens";
import { formatShortcut } from "./TrayHotkeys";
import { TrayStatus } from "./TrayStatus";
import { TauriIpcClient, type TrayKeys, type TrayPolicy } from "./ipc/real";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
afterEach(() => { cleanup(); vi.restoreAllMocks(); vi.clearAllMocks(); });

function setup(active: TrayKeys | null = ["Ctrl+Alt+7", "Ctrl+Alt+8", "Ctrl+Alt+9"], policy: TrayPolicy = { mode: "manual", memory: "off" }) {
  const client = new TauriIpcClient();
  let notify: (() => void) | undefined;
  vi.spyOn(client, "watchTrayMode").mockImplementation(async (onChanged) => {
    notify = onChanged;
    return () => { notify = undefined; };
  });
  const readPolicy = vi.spyOn(client, "readTrayPolicy").mockResolvedValue(policy);
  vi.spyOn(client, "readTrayRecent").mockResolvedValue(null);
  vi.spyOn(client, "readTrayExceptionActions").mockResolvedValue(null);
  vi.spyOn(client, "openTrayExceptions").mockResolvedValue("skipped");
  vi.spyOn(client, "setTrayGlobal").mockResolvedValue("cancelled");
  const get = vi.spyOn(client, "readTrayHotkeys").mockResolvedValue({ active, revision: 1, problem: active ? null : "invalid" });
  const save = vi.spyOn(client, "setTrayHotkeys").mockResolvedValue("settled");
  render(<TrayStatus client={client} />);
  return { client, get, save, readPolicy, trigger: () => notify?.() };
}

function hexChannels(hex: string): [number, number, number] {
  const clean = hex.replace("#", "");
  return [0, 2, 4].map(o => Number.parseInt(clean.slice(o, o + 2), 16)) as [number, number, number];
}

function mixSrgb(baseHex: string, tintHex: string, pct: number): string {
  const base = hexChannels(baseHex);
  const tint = hexChannels(tintHex);
  const ratio = pct / 100;
  return "#" + base.map((c, i) => Math.round(c * (1 - ratio) + tint[i] * ratio).toString(16).padStart(2, "0")).join("");
}

function contrastRatio(fgHex: string, bgHex: string): number {
  const lum = (hex: string) => {
    const [r, g, b] = hexChannels(hex).map(c => {
      const s = c / 255;
      return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
    });
    return 0.2126 * r + 0.7152 * g + 0.0722 * b;
  };
  const l1 = lum(fgHex);
  const l2 = lum(bgHex);
  return (Math.max(l1, l2) + 0.05) / (Math.min(l1, l2) + 0.05);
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

  it("外部 revision 收敛为与草稿一致时自动清除未保存草稿提示点", async () => {
    const { get, readPolicy, trigger } = setup();
    await screen.findByText("当前不会自动调整新窗口，可先用快捷键手动试调。");

    fireEvent.click(screen.getByRole("button", { name: "快捷键" }));
    await screen.findByText("当前组合已生效。");

    fireEvent.click(screen.getByRole("button", { name: "字母区" }));
    expect(screen.getByRole("button", { name: "快捷键" }).getAttribute("data-unsaved")).toBe("true");

    // 外部原生面板保存了相同字母区组合，revision 递增并触发策略刷新
    get.mockResolvedValue({ active: ["Ctrl+Alt+Shift+J", "Ctrl+Alt+Shift+K", "Ctrl+Alt+Shift+L"], revision: 2, problem: null });
    readPolicy.mockResolvedValue({ mode: "manual", memory: "off" });
    await act(async () => { trigger(); });

    await screen.findByText("当前组合已生效。");
    await waitFor(() => {
      const keysNav = screen.getByRole("button", { name: "快捷键" });
      expect(keysNav.getAttribute("data-unsaved")).toBeNull();
      expect(keysNav.querySelector(".tray-nav-dot")).toBeNull();
    });
  });

  it("断连或降级到旧版托盘时不误报快捷键未保存提示点", async () => {
    const { save, readPolicy, trigger } = setup();
    await screen.findByText("当前不会自动调整新窗口，可先用快捷键手动试调。");

    fireEvent.click(screen.getByRole("button", { name: "快捷键" }));
    await screen.findByText("当前组合已生效。");
    fireEvent.click(screen.getByRole("button", { name: "字母区" }));
    expect(screen.getByRole("button", { name: "快捷键" }).getAttribute("data-unsaved")).toBe("true");

    // 断连态：不可编辑快捷键，不应展示未保存圆点
    readPolicy.mockResolvedValue({ mode: "unavailable", memory: "off" });
    await act(async () => { trigger(); });
    await waitFor(() => {
      expect(screen.getByRole("button", { name: "快捷键" }).getAttribute("data-unsaved")).toBeNull();
    });

    // 恢复连接后保存收到 null（降级旧版托盘）：切至只读引导并清除草稿，不再残留圆点
    readPolicy.mockResolvedValue({ mode: "manual", memory: "off" });
    await act(async () => { trigger(); });
    await screen.findByText("更改尚未保存。");
    save.mockResolvedValueOnce(null);
    fireEvent.click(screen.getByRole("button", { name: "保存并启用" }));
    await screen.findByText("打开原生面板");
    expect(screen.getByRole("button", { name: "快捷键" }).getAttribute("data-unsaved")).toBeNull();
  });

  it("按钮区分主/谨慎样式，提示条按语义设置 data-tone，且加载占位不误标谨慎样式", async () => {
    const { readPolicy } = setup(["Ctrl+Alt+7", "Ctrl+Alt+8", "Ctrl+Alt+9"], { mode: "global", memory: "active" });
    const pause = await screen.findByRole("button", { name: "暂停自动适配" });
    expect(pause.className).toContain("tray-action--primary");

    fireEvent.click(screen.getByRole("button", { name: "本次例外…" }));
    const success = await screen.findByText("本次运行将跳过这款应用。");
    expect(success.getAttribute("data-tone")).toBe("success");

    fireEvent.click(screen.getByRole("button", { name: "自动适配" }));
    const revoke = screen.getByRole("button", { name: "撤回全局授权" });
    expect(revoke.className).toContain("tray-action--caution");

    // 单独验证首次挂起加载态（policy === null）不会给占位按钮误挂 tray-action--caution
    cleanup();
    const pendingClient = new TauriIpcClient();
    vi.spyOn(pendingClient, "watchTrayMode").mockImplementation(async () => () => undefined);
    vi.spyOn(pendingClient, "readTrayPolicy").mockImplementation(() => new Promise(() => undefined));
    vi.spyOn(pendingClient, "readTrayRecent").mockResolvedValue(null);
    vi.spyOn(pendingClient, "readTrayExceptionActions").mockResolvedValue(null);
    render(<TrayStatus client={pendingClient} />);
    expect(readPolicy).toHaveBeenCalled();
    expect(document.querySelectorAll(".tray-action--caution").length).toBe(0);
  });

  it("浅色与深色下谨慎按钮悬停态对比度均满足 WCAG AA（≥ 4.5:1）", () => {
    const css = readFileSync(join(__dirname, "tray-status.css"), "utf8");
    const match = css.match(/\.tray-action--caution:hover\s*\{[^}]*color-mix\(in srgb,\s*var\(--color-danger-surface\),\s*var\(--color-danger\)\s*(\d+(?:\.\d+)?)%\)/);
    expect(match).toBeTruthy();
    const pct = Number(match![1]);
    for (const palette of [tokens.colors.light, tokens.colors.dark]) {
      const hoverBg = mixSrgb(palette.dangerSurface, palette.danger, pct);
      expect(contrastRatio(palette.danger, hoverBg)).toBeGreaterThanOrEqual(4.5);
    }
  });
});
