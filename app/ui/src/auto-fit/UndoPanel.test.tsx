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
});
