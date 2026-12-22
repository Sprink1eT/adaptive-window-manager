import { act, screen } from "@testing-library/react";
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
