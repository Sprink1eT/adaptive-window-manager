import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";

import { MockAutoFitBackend } from "../ipc/m3a-auto-fit-mock";
import { ManualClock, flush } from "./test-clock";
import { AutoFitToastController } from "./toast-controller";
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
