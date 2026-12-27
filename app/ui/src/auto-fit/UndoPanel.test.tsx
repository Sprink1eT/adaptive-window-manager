import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { MockIpcClient } from "../ipc/mock";
import type { UndoState } from "../ipc/types";
import { flush } from "./test-clock";
import { UndoPanel } from "./UndoPanel";

afterEach(cleanup);

const available: UndoState = {
  phase: "idle",
  canUndo: true,
  historyDepth: 2,
  activeItemCount: 0,
  failedCount: 0,
  lastFailure: null,
};
const empty = { ...available, canUndo: false, historyDepth: 0 };
const undoButton = { name: "撤销上一步" };

describe("主窗撤销上一步", () => {
  it("切换来源时清除在途状态，旧命令完成后不改新面板也不补拉", async () => {
    const first = new MockIpcClient({ undoState: available });
    const second = new MockIpcClient();
    const pull = vi.spyOn(second, "getUndoState");
    let finish!: () => void;
    vi.spyOn(first, "undoLast").mockImplementation(() => new Promise((resolve) => {
      finish = () => resolve({ undoState: empty });
    }));
    const { rerender } = render(<UndoPanel actions={first} />);
    await act(flush);
    fireEvent.click(screen.getByRole("button", undoButton));
    rerender(<UndoPanel actions={second} />);
    await act(flush);
    expect(screen.getByRole("button", { name: "重试" }).hasAttribute("disabled")).toBe(false);
    finish();
    await act(flush);
    expect(pull).toHaveBeenCalledTimes(1);
    expect(screen.getByRole("button", { name: "重试" })).toBeTruthy();
  });

  it("切换后才完成的旧订阅立即退订", async () => {
    const first = new MockIpcClient({ undoState: available });
    const second = new MockIpcClient();
    const stop = vi.fn();
    let finish!: () => void;
    vi.spyOn(first, "onUndoStateChanged").mockImplementation(() => new Promise((resolve) => {
      finish = () => resolve(stop);
    }));
    const { rerender } = render(<UndoPanel actions={first} />);
    rerender(<UndoPanel actions={second} />);
    await act(flush);
    finish();
    await act(flush);
    expect(stop).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole("button", undoButton)).toBeNull();
  });

  it("切换前发出的读取迟到时，不覆盖新来源的待重试状态", async () => {
    const first = new MockIpcClient();
    const second = new MockIpcClient();
    let finish!: (state: UndoState) => void;
    vi.spyOn(first, "getUndoState").mockReturnValue(new Promise((resolve) => {
      finish = resolve;
    }));
    const { rerender } = render(<UndoPanel actions={first} />);
    await act(flush);
    rerender(<UndoPanel actions={second} />);
    await act(flush);
    finish(available);
    await act(flush);
    expect(screen.getByRole("button", { name: "重试" })).toBeTruthy();
    expect(screen.queryByRole("button", undoButton)).toBeNull();
  });

  it("没有记录或处于待决阶段时隐藏，收到可撤销状态才显示", async () => {
    const client = new MockIpcClient({ undoState: empty });
    render(<UndoPanel actions={client} />);
    await act(flush);
    expect(screen.queryByRole("button", undoButton)).toBeNull();
    act(() => {
      client.pushUndoStateChanged(available);
    });
    expect(screen.getByRole("button", undoButton)).toBeTruthy();
    act(() => {
      client.pushUndoStateChanged({ ...available, phase: "pending", canUndo: false });
    });
    expect(screen.queryByRole("button", undoButton)).toBeNull();
  });

  it("首次拉取有记录时，连续点击只发一次无参 undoLast，恢复期间不再提供撤销", async () => {
    const client = new MockIpcClient({ undoState: available });
    const undoLast = vi.spyOn(client, "undoLast");
    render(<UndoPanel actions={client} />);
    await act(flush);
    const button = screen.getByRole("button", undoButton);
    fireEvent.click(button);
    expect(button.hasAttribute("disabled")).toBe(true);
    fireEvent.click(button);
    expect(undoLast.mock.calls).toEqual([[]]);
    await act(flush);
    expect(screen.getByText("正在撤销")).toBeTruthy();
    expect(screen.queryByRole("button", undoButton)).toBeNull();
    act(() => {
      client.pushUndoStateChanged({ ...available, historyDepth: 1 });
    });
    expect(screen.getByRole("button", undoButton).hasAttribute("disabled")).toBe(false);
  });

  it("失败终态推送先到时，迟到的恢复中响应不能覆盖重试和放弃", async () => {
    const client = new MockIpcClient({ undoState: available });
    const failed = await new MockIpcClient().getUndoState();
    const undoLast = client.undoLast.bind(client);
    vi.spyOn(client, "undoLast").mockImplementationOnce(async () => {
      const response = await undoLast();
      client.pushUndoStateChanged(failed);
      return response;
    });
    render(<UndoPanel actions={client} />);
    await act(flush);
    // 补拉不可用，确保没有靠它掩盖迟到响应覆盖推送的问题。
    vi.spyOn(client, "getUndoState").mockRejectedValueOnce(new Error());
    fireEvent.click(screen.getByRole("button", undoButton));
    await act(flush);
    expect(screen.queryByRole("button", undoButton)).toBeNull();
    expect(screen.getByRole("button", { name: "重试" }).hasAttribute("disabled")).toBe(false);
    expect(screen.getByRole("button", { name: "放弃" }).hasAttribute("disabled")).toBe(false);
  });

  it.each([0, 1])("快速撤销完成后忽略双击的第二下，接受下一次独立激活（detail=%i）", async (detail) => {
    const client = new MockIpcClient({ undoState: available });
    const undoLast = vi.spyOn(client, "undoLast").mockImplementationOnce(async () => {
      const undoState = { ...available, historyDepth: 1 };
      client.pushUndoStateChanged(undoState);
      return { undoState };
    });
    render(<UndoPanel actions={client} />);
    await act(flush);
    fireEvent.click(screen.getByRole("button", undoButton), { detail: 1 });
    await act(flush);
    fireEvent.click(screen.getByRole("button", undoButton), { detail: 2 });
    await act(flush);
    expect(undoLast).toHaveBeenCalledTimes(1);
    fireEvent.click(screen.getByRole("button", undoButton), { detail });
    await act(flush);
    expect(undoLast).toHaveBeenCalledTimes(2);
  });

  it("后端告知已无记录时，即使补拉失败也不再显示撤销", async () => {
    const client = new MockIpcClient({
      undoState: available,
      failures: { undo_last: { code: "undo_empty", message: "empty" } },
    });
    render(<UndoPanel actions={client} />);
    await act(flush);
    vi.spyOn(client, "getUndoState").mockRejectedValueOnce(new Error());
    fireEvent.click(screen.getByRole("button", undoButton));
    await act(flush);
    expect(screen.queryByRole("button", undoButton)).toBeNull();
  });

  it("正在恢复态使用中性忙碌卡片而不是错误红框，失败待重试态才使用警示卡片", async () => {
    const client = new MockIpcClient({
      undoState: { ...available, canUndo: false, phase: "restoring", activeItemCount: 1 },
    });
    render(<UndoPanel actions={client} />);
    await act(flush);
    const busyCard = screen.getByText("正在撤销").closest("section");
    expect(busyCard?.className).toContain("card--busy");
    expect(busyCard?.className).not.toContain("card--attention");
    expect(document.querySelector('.status-dot[data-status="busy"]')).toBeTruthy();

    act(() => {
      client.pushUndoStateChanged({
        ...available,
        canUndo: false,
        phase: "retry_required",
        failedCount: 1,
        lastFailure: { windowId: "w", reasonCode: "state_mismatch" },
      });
    });
    const attentionCard = screen.getByText("撤销没能完成").closest("section");
    expect(attentionCard?.className).toContain("card--attention");
    expect(document.querySelector('.status-dot[data-status="unavailable"]')).toBeTruthy();
  });
});
