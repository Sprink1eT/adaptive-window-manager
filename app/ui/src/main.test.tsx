import { act, fireEvent, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createRoot } from "react-dom/client";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

// 只模拟 Tauri 边界，让主窗经过与正式入口相同的握手校验。
vi.mock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => ({ label: "main" }) }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(async () => () => undefined) }));
vi.mock("react-dom/client", async (original) => {
  const dom = await original<typeof import("react-dom/client")>();
  return { ...dom, createRoot: vi.fn(dom.createRoot) };
});

beforeEach(() => {
  vi.resetModules();
  vi.stubEnv("VITE_IPC_ADAPTER", "real");
  document.body.innerHTML = '<div id="root"></div>';
});

afterEach(() => {
  act(() => vi.mocked(createRoot).mock.results[0]?.value.unmount());
  document.body.replaceChildren();
  window.history.replaceState(null, "", "/");
  vi.unstubAllEnvs();
  vi.clearAllMocks();
});

async function start() {
  await act(async () => {
    await import("./main");
    await vi.dynamicImportSettled();
  });
}

describe("主窗启动", () => {
  it("握手完成前不读取或订阅，成功后挂载常规页", async () => {
    let accept!: () => void;
    vi.mocked(invoke).mockReturnValueOnce(new Promise((resolve) => {
      accept = () => resolve({ contractVersion: "1.0.0", compatible: true });
    }));
    await start();
    expect(invoke).toHaveBeenCalledWith("ipc_handshake", { request: { requestedContractVersion: "1.0.0" } });
    expect(invoke).toHaveBeenCalledTimes(1);
    expect(listen).not.toHaveBeenCalled();
    expect(screen.queryByRole("main")).toBeNull();
    await act(async () => accept());
    expect(screen.getByRole("heading", { name: "常规" })).toBeTruthy();
    expect(invoke).toHaveBeenCalledWith("group_availability");
    expect(invoke).toHaveBeenCalledWith("get_undo_state", { request: {} });
  });

  it("普通启动介绍页只在握手后读取设置并默认保持关闭", async () => {
    window.history.replaceState(null, "", "/index.html#welcome");
    vi.mocked(invoke).mockImplementation(async <T,>(command: string) => {
      if (command === "ipc_handshake") return { contractVersion: "1.0.0", compatible: true } as T;
      if (command === "get_settings") return { settings: { windowBackground: "mica", motionLevel: "full" } } as T;
      throw new Error("unavailable");
    });
    await start();
    expect(vi.mocked(invoke).mock.calls[0][0]).toBe("ipc_handshake");
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "保持关闭" }));
    expect(vi.mocked(invoke).mock.calls.some(([command]) => command === "set_settings")).toBe(false);
  });

  it.each(["不兼容", "调用失败"])("握手%s时仅显示固定提示", async (cause) => {
    window.history.replaceState(null, "", "/index.html#welcome");
    if (cause === "不兼容") {
      vi.mocked(invoke).mockResolvedValueOnce({ contractVersion: "2.0.0", compatible: false });
    } else {
      vi.mocked(invoke).mockRejectedValueOnce({ code: "internal", message: "raw details" });
    }
    await start();
    expect(invoke).toHaveBeenCalledTimes(1);
    expect(listen).not.toHaveBeenCalled();
    expect(screen.getByRole("alert").textContent).toBe("无法连接适窗后台，请重启适窗。");
    expect(document.body.textContent).not.toContain("raw details");
  });
});

describe("智能托盘独立管理页", () => {
  it("主窗先握手再订阅与读取，失效后以最新读取为准，不启动旧托盘命令", async () => {
    window.history.replaceState(null, "", "/index.html#smart-tray");
    const fixture = (await import("./ipc/fixtures/smart-tray-state-v1.json")).default;
    let finish!: (value: unknown) => void;
    const first = new Promise((resolve) => { finish = resolve; });
    const policy = (await import("./ipc/fixtures/smart-tray-memory-v1.json")).default.read;
    const latest = policy.cases.find(c => c.response.memory === "paused")!.response;
    const reads = vi.fn().mockReturnValueOnce(first).mockResolvedValue(latest);
    vi.mocked(invoke).mockImplementation(async <T,>(cmd: string) => {
      if (cmd === "ipc_handshake") return { contractVersion: "1.0.0", compatible: true } as T;
      if (cmd === "get_smart_tray_recent_detail") return { outcome: "none", recheckOriginal: false, reason: null } as T;
      if (cmd === "get_smart_tray_hotkeys_v2") return { active: null, revision: 1, problem: "invalid" } as T;
      return reads();
    });
    await start();
    expect(invoke).toHaveBeenCalledTimes(2);
    expect(vi.mocked(invoke).mock.calls[0][0]).toBe("ipc_handshake");
    expect(invoke).toHaveBeenLastCalledWith(policy.command, { request: {} });
    expect(vi.mocked(listen).mock.invocationCallOrder.at(-1)!).toBeLessThan(
      vi.mocked(invoke).mock.invocationCallOrder[1],
    );
    const [name, handler, options] = vi.mocked(listen).mock.calls.at(-1)!;
    expect(name).toBe(fixture.event.name);
    expect(options?.target).toEqual({ kind: "WebviewWindow", label: "main" });
    await act(async () => handler({ event: name, id: 1, payload: fixture.event.payload }));
    expect(screen.getByText("自动适配已暂停")).toBeTruthy();
    await act(async () => finish({ mode: "global", memory: "active" }));
    expect(screen.getByText("自动适配已暂停")).toBeTruthy();
    expect(screen.getByText("设置快捷键")).toBeTruthy();
    const warn = vi.spyOn(console, "warn").mockImplementation(() => undefined);
    try {
      await act(async () => handler({ event: name, id: 2, payload: { contractVersion: "bad" } }));
      expect(screen.getByText("未连接")).toBeTruthy();
      expect(screen.queryByText("设置快捷键")).toBeNull();
      expect(warn).toHaveBeenCalledWith("IPC 事件契约违规", expect.objectContaining({ eventName: name }));
      expect(reads).toHaveBeenCalledTimes(2);
    } finally { warn.mockRestore(); }
  });

  it("未知状态不推断为开启，允许手动重试", async () => {
    window.history.replaceState(null, "", "/index.html#smart-tray");
    vi.mocked(invoke)
      .mockResolvedValueOnce({ contractVersion: "1.0.0", compatible: true })
      .mockResolvedValueOnce({ mode: "unknown" })
      .mockResolvedValueOnce({ mode: "global", memory: "off" });
    await start();
    expect(screen.getByText("未连接")).toBeTruthy();
    await act(async () => screen.getByRole("button", { name: "重新连接" }).click());
    expect(screen.getByText("已开启，等待新窗口")).toBeTruthy();
  });
});

describe("智能托盘管理页外观", () => {
  const key = "awm.smart-tray.theme";

  afterEach(() => {
    vi.restoreAllMocks();
    localStorage.removeItem(key);
    delete document.documentElement.dataset.theme;
  });

  it.each([
    ["#smart-tray", "dark", "dark"],
    ["#smart-tray", "light", "light"],
    ["#smart-tray", "invalid", undefined],
    ["#welcome", "dark", undefined],
    ["", "light", undefined],
  ])("入口 %s 在握手前处理 %s", async (hash, saved, expected) => {
    localStorage.setItem(key, saved);
    window.history.replaceState(null, "", "/index.html" + hash);
    vi.mocked(invoke).mockImplementationOnce(() => new Promise(() => {}));
    await start();
    expect(document.documentElement.dataset.theme).toBe(expected);
    expect(localStorage.getItem(key)).toBe(saved);
    expect(screen.queryByRole("main")).toBeNull();
  });

  it("无法读写时保留本页选择，恢复后可保存或清除固定主题", async () => {
    window.history.replaceState(null, "", "/index.html#smart-tray");
    const storage = vi.spyOn(window, "localStorage", "get").mockImplementation(() => { throw new Error(); });
    vi.mocked(invoke).mockResolvedValueOnce({ contractVersion: "1.0.0", compatible: true })
      .mockRejectedValue(new Error());
    await start();
    await act(async () => screen.getByRole("button", { name: "设置" }).click());
    const select = screen.getByLabelText("管理页外观") as HTMLSelectElement;
    const choose = (value: string) => fireEvent.change(select, { target: { value } });
    const warning = /下次打开时可能无法保留/;
    expect(select.value).toBe("system");
    expect(screen.getByText(warning)).toBeTruthy();
    choose("light");
    expect(document.documentElement.dataset.theme).toBe("light");
    expect(screen.getByText(warning)).toBeTruthy();
    storage.mockRestore();
    choose("dark");
    expect(localStorage.getItem(key)).toBe("dark");
    expect(screen.queryByText(warning)).toBeNull();
    vi.spyOn(Storage.prototype, "removeItem").mockImplementationOnce(() => {});
    choose("system");
    expect(document.documentElement.dataset.theme).toBeUndefined();
    expect(screen.getByText(warning)).toBeTruthy();
    choose("light");
    choose("system");
    expect(localStorage.getItem(key)).toBeNull();
    expect(screen.queryByText(warning)).toBeNull();
  });
});
