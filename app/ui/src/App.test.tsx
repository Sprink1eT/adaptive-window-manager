import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { MockIpcClient } from "./ipc";
import { App } from "./App";
import { ManualClock, flush } from "./auto-fit/test-clock";
import { MockAutoFitBackend } from "./ipc/m3a-auto-fit-mock";

// 主窗口（#171）：常规页只读状态与撤销处，数据来自模拟后端。
function setup(options: { unavailable?: boolean } = {}) {
  const clock = new ManualClock(1760000002000);
  const backend = new MockAutoFitBackend({ nowMs: clock.now, schedule: null });
  backend.setUnavailable(options.unavailable === true);
  render(<App autoFit={backend.mainClient()} undo={backend.undoActions()} />);
  return { backend };
}

afterEach(cleanup);

describe("首次启动介绍", () => {
  function open(settings: MockIpcClient) {
    const backend = new MockAutoFitBackend({ schedule: null });
    return render(<App autoFit={backend.mainClient()} undo={backend.undoActions()} settings={settings} />);
  }

  it.each([["启用自动适配", "enabled"], ["保持关闭", "kept_off"]] as const)(
    "旧响应缺少字段时询问一次，选择%s后重开不再询问",
    async (label, choice) => {
      const settings = new MockIpcClient();
      const page = open(settings);
      await act(flush);
      const buttons = screen.getAllByRole("button");
      expect(buttons.map((button) => button.textContent)).toEqual(["启用自动适配", "保持关闭"]);
      expect(document.activeElement).toBe(buttons[1]);
      await act(async () => {
        fireEvent.click(screen.getByRole("button", { name: label }));
        await flush();
      });
      expect((await settings.getSettings()).settings.autoFitOnboarding).toBe(choice);
      expect(screen.queryByRole("dialog")).toBeNull();
      page.unmount();
      open(settings);
      await act(flush);
      expect(screen.queryByRole("dialog")).toBeNull();
    },
  );

  it("首次读取设置失败时可重试，读取成功前不提交选择", async () => {
    const settings = new MockIpcClient();
    vi.spyOn(settings, "getSettings").mockRejectedValueOnce(new Error("unavailable"));
    const write = vi.spyOn(settings, "setSettings");
    open(settings);
    await act(flush);
    expect(screen.queryByRole("dialog")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "重新读取" }));
    await act(flush);
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "保持关闭" }));
    expect(write).not.toHaveBeenCalled();
  });

  it("旧后端忽略选择或保存失败时不冒充成功，仍能选择保持关闭", async () => {
    const settings = new MockIpcClient();
    const write = vi.spyOn(settings, "setSettings")
      .mockResolvedValueOnce(await settings.getSettings())
      .mockRejectedValueOnce(new Error("failed"));
    open(settings);
    await act(flush);
    for (let i = 0; i < 2; i++) {
      fireEvent.click(screen.getByRole("button", { name: "启用自动适配" }));
      await act(flush);
      expect(screen.getByRole("alert")).toBeTruthy();
      expect(document.activeElement).toBe(screen.getByRole("button", { name: "保持关闭" }));
    }
    fireEvent.click(screen.getByRole("button", { name: "保持关闭" }));
    await act(flush);
    expect(write).toHaveBeenCalledTimes(3);
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("模态框锁住 Tab 循环、关联描述文本，且按 Esc 安全选择保持关闭", async () => {
    const settings = new MockIpcClient();
    open(settings);
    await act(flush);
    const dialog = screen.getByRole("dialog");
    expect(dialog.getAttribute("aria-describedby")).toBe("onboarding-desc");
    const enable = screen.getByRole("button", { name: "启用自动适配" });
    const keepClosed = screen.getByRole("button", { name: "保持关闭" });
    expect(document.activeElement).toBe(keepClosed);

    fireEvent.keyDown(document, { key: "Tab" });
    expect(document.activeElement).toBe(enable);
    fireEvent.keyDown(document, { key: "Tab", shiftKey: true });
    expect(document.activeElement).toBe(keepClosed);

    await act(async () => {
      fireEvent.keyDown(document, { key: "Escape" });
      await flush();
    });
    expect((await settings.getSettings()).settings.autoFitOnboarding).toBe("kept_off");
    expect(screen.queryByRole("dialog")).toBeNull();
  });
});

describe("主窗口常规页", () => {
  it("显示快照里的开关实际值，托盘切换后跟着变，且没有可点的开关", async () => {
    const { backend } = setup();
    await act(flush);
    expect(screen.getByRole("heading", { name: "常规" })).toBeTruthy();
    expect(screen.getByText("自动适配：开")).toBeTruthy();
    expect(screen.queryByRole("switch")).toBeNull();
    expect(screen.queryByRole("checkbox")).toBeNull();

    await act(async () => {
      backend.setPaused(true);
      await flush();
    });
    expect(screen.getByText("自动适配：已暂停")).toBeTruthy();
    expect(screen.getByText("自动适配：已暂停").closest("section")?.className).toContain("card--caution");

    await act(async () => {
      backend.setSwitchEnabled(false);
      await flush();
    });
    expect(screen.getByText("自动适配：已关闭")).toBeTruthy();
    expect(screen.getByText("同时处于暂停中；暂停结束也不会自动打开开关。")).toBeTruthy();
  });

  it("读不到开关状态时显示“读不到”，不猜开关值", async () => {
    setup({ unavailable: true });
    await act(flush);
    const title = screen.getByText("暂时读不到自动适配状态");
    expect(title).toBeTruthy();
    expect(title.closest("section")?.className).toContain("card--attention");
    expect(screen.queryByText("自动适配：开")).toBeNull();
  });

  it("撤销失败后出现撤销处；放弃后撤销处消失", async () => {
    const { backend } = setup();
    await act(flush);
    expect(screen.queryByText("撤销没能完成")).toBeNull();

    backend.setNextUndoOutcome("moved_by_user");
    await act(async () => {
      const toast = (await backend.toastClient().getToastState()).toast!;
      await backend.toastClient().undoToast({
        sessionId: toast.sessionId,
        toastId: toast.toastId,
        undoToken: toast.undoToken,
        expectedRevision: toast.revision,
      });
      await flush();
    });
    expect(screen.getByText("撤销没能完成")).toBeTruthy();
    // 原因码只给主窗状态机，不显示在界面上。
    expect(screen.queryByText(/moved_by_user/)).toBeNull();

    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "放弃" }));
      await flush();
    });
    expect(screen.queryByText("撤销没能完成")).toBeNull();
  });

  it("重试成功后撤销处消失", async () => {
    const { backend } = setup();
    backend.setNextUndoOutcome("unknown");
    await act(async () => {
      const toast = (await backend.toastClient().getToastState()).toast!;
      await backend.toastClient().undoToast({
        sessionId: toast.sessionId,
        toastId: toast.toastId,
        undoToken: toast.undoToken,
        expectedRevision: toast.revision,
      });
      await flush();
    });
    expect(screen.getByRole("button", { name: "重试" })).toBeTruthy();
    backend.setNextUndoOutcome("success");
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "重试" }));
      await flush();
    });
    expect(screen.queryByText("撤销没能完成")).toBeNull();
  });
});
