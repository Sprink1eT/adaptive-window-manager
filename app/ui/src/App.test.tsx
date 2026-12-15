import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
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
    expect(screen.getByText("暂时读不到自动适配状态")).toBeTruthy();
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
