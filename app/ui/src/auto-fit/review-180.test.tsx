// PR #180 审查返修的回归测试：每条先能复现问题，再随修复转绿。
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";

import type { IpcError, UndoState, UndoStateChangedEvent } from "../ipc/types";
import { MockAutoFitBackend } from "../ipc/m3a-auto-fit-mock";
import { ManualClock, flush } from "./test-clock";
import { AutoFitToastController } from "./toast-controller";
import { ToastHost } from "./ToastHost";
import { UndoPanel } from "./UndoPanel";
import type { MainUndoActions } from "./undo-actions";

afterEach(cleanup);

const ISSUED = 1760000001000;

function undoState(phase: UndoState["phase"]): UndoState {
  const failed = phase === "retry_required";
  return {
    canUndo: false,
    phase,
    historyDepth: 1,
    activeItemCount: phase === "restoring" ? 1 : 0,
    failedCount: failed ? 1 : 0,
    lastFailure: failed ? { windowId: "win-test", reasonCode: "state_mismatch" } : null,
  };
}

function event(state: UndoState, changedAtMs: number): UndoStateChangedEvent {
  return { contractVersion: "1.0.0", undoState: state, changedAtMs };
}

/** 手动控制的主窗撤销接口：命令响应何时到达由测试决定，用来造乱序。 */
function manualUndoActions(initial: UndoState) {
  let handler: ((value: UndoStateChangedEvent) => void) | null = null;
  const pending: { resolve: (value: { undoState: UndoState }) => void; reject: (error: unknown) => void }[] = [];
  let current = initial;
  const actions: MainUndoActions = {
    getUndoState: () => Promise.resolve(current),
    retryUndo: () =>
      new Promise((resolve, reject) => {
        pending.push({ resolve, reject });
      }),
    abandonUndo: () =>
      new Promise((resolve, reject) => {
        pending.push({ resolve: (value) => resolve({ ...value, abandonedWindowIds: [] }), reject });
      }),
    onUndoStateChanged: (next) => {
      handler = next;
      return Promise.resolve(() => {
        handler = null;
      });
    },
  };
  return {
    actions,
    push(state: UndoState, at: number) {
      current = state;
      handler?.(event(state, at));
    },
    setCurrent(state: UndoState) {
      current = state;
    },
    respond(state: UndoState) {
      pending.shift()!.resolve({ undoState: state });
    },
    fail(error: IpcError) {
      pending.shift()!.reject(error);
    },
  };
}

describe("返修 1：首次加载不误隐藏第一条提示", () => {
  it("提示窗打开时已有提示：同步完成前不报告“不可见”，宿主不会先把窗口隐藏", async () => {
    // 受控时钟、样例有效期内（样例截止在 ISSUED + 10000）。
    const clock = new ManualClock(ISSUED + 500);
    const backend = new MockAutoFitBackend({ nowMs: clock.now, schedule: clock.setTimer });
    const reports: boolean[] = [];
    render(
      <ToastHost
        client={backend.toastClient()}
        now={clock.now}
        setTimer={clock.setTimer}
        onVisibilityChange={(visible) => reports.push(visible)}
      />,
    );
    expect(reports).toEqual([]);
    await act(flush);
    expect(screen.getByRole("status").textContent).toContain("820 × 640");
    expect(reports).toEqual([true]);
  });

  it("提示窗打开时没有提示：同步完成后才报告一次“不可见”", async () => {
    const clock = new ManualClock(ISSUED + 500);
    const backend = new MockAutoFitBackend({ nowMs: clock.now, schedule: clock.setTimer, initialToast: null });
    const reports: boolean[] = [];
    render(
      <ToastHost
        client={backend.toastClient()}
        now={clock.now}
        setTimer={clock.setTimer}
        onVisibilityChange={(visible) => reports.push(visible)}
      />,
    );
    expect(reports).toEqual([]);
    await act(flush);
    expect(reports).toEqual([false]);
  });
});

describe("返修 2：撤销恢复中不误报失败，乱序响应不卡住", () => {
  it("恢复中（首次撤销或重试都可能）显示“正在撤销”，不显示失败标题", async () => {
    const manual = manualUndoActions(undoState("restoring"));
    render(<UndoPanel actions={manual.actions} />);
    await act(flush);
    expect(screen.getByText("正在撤销")).toBeTruthy();
    expect(screen.queryByText("撤销没能完成")).toBeNull();
  });

  it("重试被后端判忙（恢复已在进行）不显示“操作没有成功”", async () => {
    const manual = manualUndoActions(undoState("retry_required"));
    render(<UndoPanel actions={manual.actions} />);
    await act(flush);
    fireEvent.click(screen.getByRole("button", { name: "重试" }));
    manual.setCurrent(undoState("restoring"));
    await act(async () => {
      manual.fail({ code: "busy", message: "busy", reasonCode: "restoring" });
      await flush();
    });
    expect(screen.queryByText("操作没有成功，请稍后再试。")).toBeNull();
    expect(screen.getByText("正在撤销")).toBeTruthy();
  });

  it("恢复结束事件先到、重试响应（恢复中）后到：撤销处按最新状态消失，不卡在恢复中", async () => {
    const manual = manualUndoActions(undoState("retry_required"));
    render(<UndoPanel actions={manual.actions} />);
    await act(flush);
    fireEvent.click(screen.getByRole("button", { name: "重试" }));
    await act(async () => {
      manual.push(undoState("restoring"), ISSUED + 2000);
      manual.push(undoState("idle"), ISSUED + 2001);
      manual.respond(undoState("restoring"));
      await flush();
    });
    expect(screen.queryByText("正在撤销")).toBeNull();
    expect(screen.queryByText("撤销没能完成")).toBeNull();
  });

  it("模拟后端按契约先回“恢复中”：重试成功后撤销处消失、提示关闭", async () => {
    const clock = new ManualClock(ISSUED + 1000);
    const backend = new MockAutoFitBackend({ nowMs: clock.now, schedule: null });
    backend.setNextUndoOutcome("window_closed");
    const toast = (await backend.toastClient().getToastState()).toast!;
    await backend.toastClient().undoToast({ ...toast, expectedRevision: toast.revision });
    render(<UndoPanel actions={backend.undoActions()} />);
    await act(flush);
    backend.setNextUndoOutcome("success");
    const response = backend.undoActions().retryUndo();
    await act(async () => {
      expect((await response).undoState.phase).toBe("restoring");
      await flush();
    });
    expect(screen.queryByText("撤销没能完成")).toBeNull();
    expect(screen.queryByText("正在撤销")).toBeNull();
    expect((await backend.toastClient().getToastState()).toast?.phase).toBe("closed");
  });
});

describe("返修 3：悬停状态不残留到下一条提示", () => {
  it("鼠标停在提示上时提示被撤销收尾（没有离开事件），下一条提示不被保活到 60 秒", async () => {
    const clock = new ManualClock(ISSUED + 1000);
    const backend = new MockAutoFitBackend({ nowMs: clock.now, schedule: clock.setTimer });
    const holds: string[] = [];
    const client = backend.toastClient();
    const controller = new AutoFitToastController({
      client: {
        ...client,
        setToastHold: (request) => {
          holds.push(`${request.toastId}:${request.action}`);
          return client.setToastHold(request);
        },
      },
      now: clock.now,
      setTimer: clock.setTimer,
      fadeMs: 0,
    });
    await controller.start();
    controller.pointerEnter();
    await flush();
    controller.clickUndo();
    await flush();
    clock.advance(1000); // “已撤销”收尾，卡片卸载，浏览器不会再发离开事件
    expect(controller.view().kind).toBe("hidden");

    backend.fitNewWindow({ width: 1280, height: 900 });
    await flush();
    expect(holds).toEqual(["toast-1:hold"]);
    expect((await client.getToastState()).toast?.expiresAtMs).toBe(clock.nowMs + 10000);
    clock.advance(10000);
    expect(controller.view().kind).toBe("hidden");
  });

  it("鼠标停在提示上时被新一轮取代，新提示不继承悬停", async () => {
    const clock = new ManualClock(ISSUED + 1000);
    const backend = new MockAutoFitBackend({ nowMs: clock.now, schedule: clock.setTimer });
    const client = backend.toastClient();
    const controller = new AutoFitToastController({ client, now: clock.now, setTimer: clock.setTimer });
    await controller.start();
    controller.pointerEnter();
    await flush();
    backend.fitNewWindow({ width: 1024, height: 768 });
    await flush();
    expect((await client.getToastState()).toast).toMatchObject({ toastId: "toast-2", held: false });
  });

  it("新卡片上再次进入仍会正常保活", async () => {
    const clock = new ManualClock(ISSUED + 1000);
    const backend = new MockAutoFitBackend({ nowMs: clock.now, schedule: clock.setTimer });
    const client = backend.toastClient();
    const controller = new AutoFitToastController({ client, now: clock.now, setTimer: clock.setTimer });
    await controller.start();
    controller.pointerEnter();
    await flush();
    backend.fitNewWindow({ width: 1024, height: 768 });
    await flush();
    controller.pointerEnter();
    await flush();
    expect((await client.getToastState()).toast).toMatchObject({ toastId: "toast-2", held: true });
  });
});
