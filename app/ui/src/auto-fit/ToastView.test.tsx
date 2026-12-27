import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { tokens } from "../../tokens";
import { MockAutoFitBackend } from "../ipc/m3a-auto-fit-mock";
import { ManualClock, flush } from "./test-clock";
import { AutoFitToastController } from "./toast-controller";
import { ToastHost } from "./ToastHost";
import { ToastView } from "./ToastView";

// 撤销提示视图（#171）：文案、隐私边界与不抢焦点。
async function setup() {
  const clock = new ManualClock(1760000002000);
  const backend = new MockAutoFitBackend({ nowMs: clock.now, schedule: clock.setTimer, initialToast: null });
  const controller = new AutoFitToastController({
    client: backend.toastClient(),
    now: clock.now,
    setTimer: clock.setTimer,
    fadeMs: 0,
  });
  const visibility: boolean[] = [];
  render(<ToastView controller={controller} exitMs={0} onVisibilityChange={(v) => visibility.push(v)} />);
  await act(async () => {
    await controller.start();
    await flush();
  });
  return { clock, backend, controller, visibility };
}

afterEach(cleanup);

describe("撤销提示视图", () => {
  it.each([false, true])("已撤销只等待一次淡出，强制减动为 %s", async (reduce) => {
    const clock = new ManualClock(1760000002000);
    const backend = new MockAutoFitBackend({ nowMs: clock.now, schedule: clock.setTimer });
    const client = backend.toastClient();
    const report = vi.spyOn(client, "reportToastSurfaceEmpty");
    const subscribe = vi.spyOn(client, "onToastChanged");
    const host = (force: boolean) => (
      <ToastHost client={client} now={clock.now} setTimer={clock.setTimer} reportSurfaceEmpty forceReducedMotion={force} />
    );
    const { rerender } = render(host(false));
    await act(flush);
    fireEvent.click(screen.getByRole("button", { name: "撤销" }));
    await act(flush);
    rerender(host(reduce));
    act(() => clock.advance(tokens.motion.undoneHoldMs));
    if (!reduce) {
      expect(screen.getByRole("status").dataset.leaving).toBe("true");
      expect(report).not.toHaveBeenCalled();
      act(() => clock.advance(tokens.motion.panelMs));
    }
    expect(screen.queryByRole("status")).toBeNull();
    expect(report).toHaveBeenCalledTimes(1);
    expect(subscribe).toHaveBeenCalledTimes(1);
  });

  it("失败提示退场时立即禁用打开按钮，稳定卡片不重建订阅或尺寸观察", async () => {
    const clock = new ManualClock(1760000002000);
    const backend = new MockAutoFitBackend({ nowMs: clock.now, schedule: clock.setTimer });
    const controller = new AutoFitToastController({ client: backend.toastClient(), now: clock.now, setTimer: clock.setTimer });
    await controller.start();
    const subscribe = vi.spyOn(controller, "subscribe");
    const observe = vi.fn();
    const disconnect = vi.fn();
    vi.stubGlobal("ResizeObserver", class { observe = observe; disconnect = disconnect; });
    try {
      render(<ToastView controller={controller} exitMs={220} onContentHeight={() => undefined} setTimer={clock.setTimer} />);
      backend.setNextUndoOutcome("blocked_by_system");
      fireEvent.click(screen.getByRole("button", { name: "撤销" }));
      await act(flush);
      const failed = controller.inspect().toast!;
      act(() => controller.applyPush({ ...failed, phase: "closed", revision: failed.revision + 1 }));
      expect(screen.getByRole("button", { name: "打开适窗" }).hasAttribute("disabled")).toBe(true);
      expect(subscribe).toHaveBeenCalledTimes(1);
      expect(observe).toHaveBeenCalledTimes(1);
      act(() => clock.advance(220));
      expect(disconnect).toHaveBeenCalledTimes(1);
    } finally {
      controller.dispose();
      vi.unstubAllGlobals();
    }
  });
  it("显示“已适配 · W × H”与撤销按钮，不出现应用名、图标或位置，也不抢焦点", async () => {
    const { backend, visibility } = await setup();
    expect(visibility).toEqual([false]);
    await act(async () => {
      backend.fitNewWindow({ width: 1280, height: 900 });
      await flush();
    });
    const card = screen.getByRole("status");
    expect(card.textContent).toBe("已适配·1280 × 900撤销");
    expect(screen.getByText("1280 × 900").className).toContain("readout");
    expect(card.querySelector("img, svg, [data-app-name]")).toBeNull();
    expect(document.activeElement).toBe(document.body);
    expect(visibility).toEqual([false, true]);
  });

  it("没有尺寸时只写“已适配”", async () => {
    const { backend } = await setup();
    await act(async () => {
      backend.fitNewWindow();
      await flush();
    });
    expect(screen.getByRole("status").textContent).toBe("已适配撤销");
  });

  it("撤销成功显示“已撤销”，1 秒后消失并通知宿主隐藏", async () => {
    const { clock, backend, visibility } = await setup();
    await act(async () => {
      backend.fitNewWindow({ width: 820, height: 640 });
      await flush();
    });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "撤销" }));
      await flush();
    });
    expect(screen.getByRole("status").textContent).toBe("已撤销");
    expect(document.activeElement).not.toBe(screen.getByRole("status"));
    act(() => clock.advance(1000));
    expect(screen.queryByRole("status")).toBeNull();
    expect(visibility.at(-1)).toBe(false);
  });

  it("撤销失败显示失败文字与“打开适窗”，点击后由后端打开主窗", async () => {
    const { backend } = await setup();
    let opened = false;
    backend.onOpenMain(() => {
      opened = true;
    });
    backend.setNextUndoOutcome("blocked_by_system");
    await act(async () => {
      backend.fitNewWindow({ width: 820, height: 640 });
      await flush();
    });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "撤销" }));
      await flush();
    });
    expect(screen.getByText("系统不让适窗移动这个窗口，它可能以管理员身份运行")).toBeTruthy();
    // 出错不带数字。
    expect(screen.queryByText(/×/)).toBeNull();
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "打开适窗" }));
      await flush();
    });
    expect(opened).toBe(true);
  });

  it("鼠标进入保活、离开释放", async () => {
    const { backend } = await setup();
    await act(async () => {
      backend.fitNewWindow({ width: 820, height: 640 });
      await flush();
    });
    await act(async () => {
      fireEvent.pointerEnter(screen.getByRole("status"));
      await flush();
    });
    expect((await backend.toastClient().getToastState()).toast?.held).toBe(true);
    await act(async () => {
      fireEvent.pointerLeave(screen.getByRole("status"));
      await flush();
    });
    expect((await backend.toastClient().getToastState()).toast?.held).toBe(false);
  });
});
