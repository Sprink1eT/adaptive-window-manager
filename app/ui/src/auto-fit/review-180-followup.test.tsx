// PR #180 第二轮复审（基线 102f2b1）逐项回归，编号对应复审交接的 1–5。
// 全部用受控时钟和有效期内的样例：模拟后端、控制器、视图退场共用同一个 ManualClock，
// 不靠真实时间，也不靠微任务赶在零延时定时器之前断言。
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";

import type { AutoFitToastClient } from "../ipc/m3a-auto-fit-client";
import { MockAutoFitBackend, sampleToast } from "../ipc/m3a-auto-fit-mock";
import type { AutoFitToastSnapshot, SetAutoFitToastHoldResponse } from "../ipc/m3a-auto-fit-shapes";
import type { UndoState, UndoStateChangedEvent } from "../ipc/types";
import { ManualClock, flush } from "./test-clock";
import { AutoFitToastController } from "./toast-controller";
import { ToastHost } from "./ToastHost";
import { UndoPanel } from "./UndoPanel";
import type { MainUndoActions } from "./undo-actions";

afterEach(cleanup);

/** 样例提示的签发时刻；有效期到 ISSUED + 10000。 */
const ISSUED = 1760000001000;
const EXIT_MS = 220;

function clocked(options: { initialToast?: AutoFitToastSnapshot | null } = {}) {
  const clock = new ManualClock(ISSUED + 500);
  const backend = new MockAutoFitBackend({ nowMs: clock.now, schedule: clock.setTimer, ...options });
  return { clock, backend };
}

/** 挂提示窗宿主，时钟与定时器都用受控时钟；记录向宿主窗口报告的可见性序列。 */
function mountHost(client: AutoFitToastClient, clock: ManualClock) {
  const reports: boolean[] = [];
  const host = render(
    <ToastHost
      client={client}
      now={clock.now}
      setTimer={clock.setTimer}
      onVisibilityChange={(visible) => reports.push(visible)}
    />,
  );
  return { reports, host };
}

/** 推进受控时钟（含退场动画定时器），在 act 里让 React 提交。 */
async function advance(clock: ManualClock, ms: number): Promise<void> {
  await act(async () => {
    clock.advance(ms);
    await flush();
  });
}

function withToast(base: AutoFitToastClient, patch: Partial<AutoFitToastClient>): AutoFitToastClient {
  return { ...base, ...patch };
}

describe("复审 1：提示窗可见性报告", () => {
  it("冷启动第一条：首次同步前不报告，同步后报告一次“可见”", async () => {
    const { clock, backend } = clocked();
    const { reports } = mountHost(backend.toastClient(), clock);
    expect(reports).toEqual([]);
    await act(flush);
    expect(screen.getByRole("status").textContent).toContain("820 × 640");
    expect(reports).toEqual([true]);
  });

  it("订阅失败：不当作“没有提示”，不报告隐藏", async () => {
    const { clock, backend } = clocked();
    const client = withToast(backend.toastClient(), {
      onToastChanged: () => Promise.reject({ code: "internal", message: "listen failed" }),
    });
    const { reports } = mountHost(client, clock);
    await act(flush);
    await advance(clock, 1000);
    expect(reports).toEqual([]);
  });

  it("首次拉取失败：不报告隐藏；之后收到推送才按真实结果报告", async () => {
    const { clock, backend } = clocked({ initialToast: null });
    const client = withToast(backend.toastClient(), {
      getToastState: () => Promise.reject({ code: "internal", message: "pull failed" }),
    });
    const { reports } = mountHost(client, clock);
    await act(flush);
    expect(reports).toEqual([]);
    await act(async () => {
      backend.fitNewWindow({ width: 820, height: 640 });
      await flush();
    });
    expect(reports).toEqual([true]);
  });

  it("空响应后收到新提示：先报告一次“不可见”，再报告“可见”", async () => {
    const { clock, backend } = clocked({ initialToast: null });
    const { reports } = mountHost(backend.toastClient(), clock);
    await act(flush);
    expect(reports).toEqual([false]);
    await act(async () => {
      backend.fitNewWindow({ width: 820, height: 640 });
      await flush();
    });
    expect(screen.getByRole("status")).toBeTruthy();
    expect(reports).toEqual([false, true]);
  });

  it("撤销响应 toast 为 null（stale_state）只清目标轮：退场后报告隐藏一次，下一轮再报告显示", async () => {
    const { clock, backend } = clocked();
    const base = backend.toastClient();
    const client = withToast(base, {
      undoToast: () => Promise.resolve({ result: "stale_state", toast: null }),
    });
    const { reports } = mountHost(client, clock);
    await act(flush);
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "撤销" }));
      await flush();
    });
    // 退场动画期间卡片还在，可见性仍为 true；退场结束才报告隐藏。
    expect(reports).toEqual([true]);
    await advance(clock, EXIT_MS);
    expect(screen.queryByRole("status")).toBeNull();
    expect(reports).toEqual([true, false]);
    await act(async () => {
      backend.fitNewWindow({ width: 1024, height: 768 });
      await flush();
    });
    expect(screen.getByRole("status").textContent).toContain("1024 × 768");
    expect(reports).toEqual([true, false, true]);
  });

  it("到期隐藏后下一轮重新出现", async () => {
    const { clock, backend } = clocked();
    const { reports } = mountHost(backend.toastClient(), clock);
    await act(flush);
    await advance(clock, 9500); // 过截止，开始退场
    await advance(clock, EXIT_MS); // 走完退场
    expect(reports).toEqual([true, false]);
    expect(screen.queryByRole("status")).toBeNull();
    await act(async () => {
      backend.fitNewWindow({ width: 1024, height: 768 });
      await flush();
    });
    // 新轮的内容真的画出来了（不只是报告了“可见”）。
    const card = screen.getByRole("status");
    expect(card.getAttribute("data-phase")).toBe("shown");
    expect(card.textContent).toContain("1024 × 768");
    expect(screen.getByRole("button", { name: "撤销" })).toBeTruthy();
    expect(reports).toEqual([true, false, true]);
  });

  it("旧轮退场途中来了下一轮：旧轮的迟到隐藏不发生，新提示照常显示", async () => {
    const { clock, backend } = clocked();
    const { reports } = mountHost(backend.toastClient(), clock);
    await act(flush);
    await advance(clock, 9500); // 旧轮到期，开始退场
    expect(reports).toEqual([true]);
    await act(async () => {
      backend.fitNewWindow({ width: 1024, height: 768 });
      await flush();
    });
    await advance(clock, EXIT_MS * 2); // 旧轮退场定时器的时刻已过
    expect(screen.getByRole("status").textContent).toContain("1024 × 768");
    expect(reports).toEqual([true]);
  });

  it("“已撤销”收尾前来了下一轮：不报告隐藏，新提示照常显示", async () => {
    const { clock, backend } = clocked();
    const { reports } = mountHost(backend.toastClient(), clock);
    await act(flush);
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "撤销" }));
      await flush();
    });
    expect(screen.getByRole("status").getAttribute("data-phase")).toBe("undone");
    await advance(clock, 500);
    await act(async () => {
      backend.fitNewWindow({ width: 1024, height: 768 });
      await flush();
    });
    await advance(clock, 3000);
    expect(screen.getByRole("status").textContent).toContain("1024 × 768");
    expect(reports).toEqual([true]);
  });
});

/** 只给 UndoPanel 用的手动接口：响应与推送谁先到由测试决定。 */
function manualUndo(initial: UndoState) {
  let handler: ((event: UndoStateChangedEvent) => void) | null = null;
  let current = initial;
  const pending: ((value: { undoState: UndoState }) => void)[] = [];
  const actions: MainUndoActions = {
    getUndoState: () => Promise.resolve(current),
    retryUndo: () => new Promise((resolve) => pending.push(resolve)),
    abandonUndo: () => new Promise((resolve) => pending.push((v) => resolve({ ...v, abandonedWindowIds: [] }))),
    onUndoStateChanged: (next) => {
      handler = next;
      return Promise.resolve(() => undefined);
    },
  };
  return {
    actions,
    push(state: UndoState) {
      current = state;
      handler?.({ contractVersion: "1.0.0", undoState: state, changedAtMs: ISSUED });
    },
    respond(state: UndoState) {
      pending.shift()!({ undoState: state });
    },
  };
}

function phaseState(phase: UndoState["phase"]): UndoState {
  const failed = phase === "retry_required";
  return {
    canUndo: false,
    phase,
    historyDepth: 1,
    activeItemCount: phase === "restoring" ? 1 : 0,
    failedCount: failed ? 1 : 0,
    lastFailure: failed ? { windowId: "w", reasonCode: "state_mismatch" } : null,
  };
}

describe("复审 2：主窗撤销处的恢复中与两种到达顺序", () => {
  it.each([
    ["成功", "idle" as const, null],
    ["再次失败", "retry_required" as const, "撤销没能完成"],
  ])("命令响应（恢复中）先到、终态推送后到：%s", async (_name, finalPhase, heading) => {
    const manual = manualUndo(phaseState("retry_required"));
    render(<UndoPanel actions={manual.actions} />);
    await act(flush);
    fireEvent.click(screen.getByRole("button", { name: "重试" }));
    await act(async () => {
      manual.push(phaseState("restoring"));
      manual.respond(phaseState("restoring"));
      await flush();
    });
    expect(screen.getByText("正在撤销")).toBeTruthy();
    await act(async () => {
      manual.push(phaseState(finalPhase));
      await flush();
    });
    expect(screen.queryByText("正在撤销")).toBeNull();
    if (heading === null) {
      expect(screen.queryByRole("heading")).toBeNull();
    } else {
      expect(screen.getByText(heading)).toBeTruthy();
      expect(screen.getByRole("button", { name: "重试" }).hasAttribute("disabled")).toBe(false);
    }
  });
});

describe("复审 3：过期快照与迟到的悬停回执", () => {
  it("首次拉取拿到已过截止的快照：一帧都不显示", async () => {
    const clock = new ManualClock(ISSUED + 20000); // 已过 ISSUED + 10000
    const backend = new MockAutoFitBackend({ nowMs: () => ISSUED + 5000, schedule: null });
    const controller = new AutoFitToastController({ client: backend.toastClient(), now: clock.now, setTimer: clock.setTimer });
    const seen: string[] = [];
    controller.subscribe((view) => seen.push(view.kind));
    await controller.start();
    await flush();
    expect(seen).not.toContain("shown");
    expect(controller.view().kind).toBe("hidden");
  });

  it("推送来的快照已过截止：同样不显示", async () => {
    const clock = new ManualClock(ISSUED + 20000);
    const backend = new MockAutoFitBackend({ nowMs: clock.now, schedule: null, initialToast: null });
    const controller = new AutoFitToastController({ client: backend.toastClient(), now: clock.now, setTimer: clock.setTimer });
    const seen: string[] = [];
    controller.subscribe((view) => seen.push(view.kind));
    await controller.start();
    controller.applyPush(sampleToast());
    expect(seen).not.toContain("shown");
  });

  /** hold 响应由测试决定何时送达的控制器。 */
  async function heldLate(initialToast?: AutoFitToastSnapshot | null) {
    const clock = new ManualClock(ISSUED + 1000);
    const backendClock = new ManualClock(ISSUED + 1000);
    const backend = new MockAutoFitBackend({ nowMs: backendClock.now, schedule: null, initialToast });
    const client = backend.toastClient();
    const actions: string[] = [];
    const deliveries: (() => Promise<void>)[] = [];
    const controller = new AutoFitToastController({
      client: {
        ...client,
        setToastHold: (request) => {
          actions.push(request.action);
          return new Promise<SetAutoFitToastHoldResponse>((resolve) => {
            deliveries.push(() => client.setToastHold(request).then(resolve));
          });
        },
      },
      now: clock.now,
      setTimer: clock.setTimer,
    });
    await controller.start();
    await flush();
    return { clock, backendClock, backend, client, controller, actions, deliveries };
  }

  it("有效的新修订：本地到期隐藏后迟到的 held 回执被接受，视图与修订一致，随即释放、不保活到 60 秒", async () => {
    const t = await heldLate();
    t.controller.pointerEnter();
    t.clock.advance(9000); // 本地时钟先到截止（后端时钟稍慢，还接受了 hold）
    expect(t.controller.view().kind).toBe("hidden");
    await t.deliveries.shift()!();
    await flush();
    // 修订号前进到 held 那一版：按契约参考状态机，这一版的截止在未来，内容重新可见。
    expect(t.controller.inspect().toast).toMatchObject({ revision: 2, held: true });
    expect(t.controller.view().kind).toBe("shown");
    // 指针已随卡片卸载清掉，于是马上释放。
    expect(t.actions).toEqual(["hold", "release"]);
    await t.deliveries.shift()!();
    await flush();
    expect(t.controller.inspect().toast).toMatchObject({ revision: 3, held: false });
    expect((await t.client.getToastState()).toast?.held).toBe(false);
  });

  it("陈旧回执：修订号落后于当前快照的 hold 回执被丢弃，不回退状态", async () => {
    const clock = new ManualClock(ISSUED + 1000);
    let deliver: ((response: SetAutoFitToastHoldResponse) => void) | null = null;
    const actions: string[] = [];
    const backend = new MockAutoFitBackend({ nowMs: clock.now, schedule: null });
    const controller = new AutoFitToastController({
      client: withToast(backend.toastClient(), {
        setToastHold: (request) => {
          actions.push(request.action);
          return new Promise((resolve) => {
            deliver = resolve;
          });
        },
      }),
      now: clock.now,
      setTimer: clock.setTimer,
    });
    await controller.start();
    await flush();
    controller.pointerEnter();
    // 回执送达前，后端已推来修订 3（未保活）。
    const newer = { ...sampleToast(), revision: 3, held: false, changedAtMs: ISSUED + 900 };
    controller.applyPush(newer);
    // 迟到的回执带的是修订 2。
    deliver!({ result: "held", toast: { ...sampleToast(), revision: 2, held: true, expiresAtMs: ISSUED + 60000 } });
    await flush();
    expect(controller.inspect().toast).toMatchObject({ revision: 3, held: false, expiresAtMs: ISSUED + 10000 });
    expect(controller.view()).toMatchObject({ kind: "shown", toastId: "toast-1" });
    // 指针仍在卡片上而后端说没保活：按最新状态再发一次 hold。
    expect(actions).toEqual(["hold", "hold"]);
  });

  it("旧轮的迟到回执不误关、不保活新一轮", async () => {
    const t = await heldLate();
    t.controller.pointerEnter();
    const oldRound = t.deliveries.shift()!;
    t.backendClock.advance(1000);
    const next = t.backend.fitNewWindow({ width: 1024, height: 768 })!;
    t.controller.applyPush(next);
    await flush();
    expect(t.controller.view()).toMatchObject({ kind: "shown", toastId: next.toastId });
    await oldRound();
    await flush();
    expect(t.controller.view()).toMatchObject({ kind: "shown", toastId: next.toastId });
    expect(t.controller.inspect().toast).toMatchObject({ toastId: next.toastId, held: false });
    // 新卡片上没有真实悬停，不给它发 hold。
    expect(t.actions).toEqual(["hold"]);
  });
});

describe("复审 4：命令传输失败的反馈", () => {
  const RAW = { code: "internal", message: "pipe broken: window win-7f3a" };
  function failing(base: AutoFitToastClient): AutoFitToastClient {
    return withToast(base, {
      undoToast: () => Promise.reject(RAW),
      openMainForUndo: () => Promise.reject(RAW),
    });
  }

  function expectNoRawError(): void {
    const text = document.body.textContent ?? "";
    expect(text).not.toContain("pipe broken");
    expect(text).not.toContain("win-7f3a");
    expect(text).not.toContain("internal");
  }

  it("撤销命令失败：说明没撤成、可再试，不显示原始错误，不显示“已撤销”；再点时说明消失", async () => {
    const { clock, backend } = clocked();
    const calls: string[] = [];
    const base = failing(backend.toastClient());
    const client = withToast(base, {
      undoToast: (request) => (calls.push("undo"), base.undoToast(request)),
    });
    mountHost(client, clock);
    await act(flush);
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "撤销" }));
      await flush();
    });
    expect(screen.getByText("没能撤销，可以再试一次")).toBeTruthy();
    expect(screen.getByRole("status").getAttribute("data-phase")).toBe("shown");
    expect(screen.queryByText("已撤销")).toBeNull();
    expectNoRawError();
    const button = screen.getByRole("button", { name: "撤销" });
    expect(button.hasAttribute("disabled")).toBe(false);
    act(() => {
      fireEvent.click(button);
    });
    expect(screen.queryByText("没能撤销，可以再试一次")).toBeNull();
    await act(flush);
    expect(calls).toEqual(["undo", "undo"]);
  });

  it("打开适窗命令失败：说明没打开、可再试，失败提示保留，不显示原始错误", async () => {
    const { clock, backend } = clocked();
    backend.setNextUndoOutcome("unknown");
    const base = backend.toastClient();
    const toast = (await base.getToastState()).toast!;
    await base.undoToast({ ...toast, expectedRevision: toast.revision });
    mountHost(failing(base), clock);
    await act(flush);
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "打开适窗" }));
      await flush();
    });
    expect(screen.getByText("没能打开适窗，可以再试一次")).toBeTruthy();
    expect(screen.getByRole("status").getAttribute("data-phase")).toBe("failed");
    expect(screen.getByRole("button", { name: "打开适窗" }).hasAttribute("disabled")).toBe(false);
    expectNoRawError();
  });

  it("主窗重试 / 放弃命令失败（非忙）：说明没成功，按钮可再点，不显示原始错误", async () => {
    const actions: MainUndoActions = {
      getUndoState: () => Promise.resolve(phaseState("retry_required")),
      retryUndo: () => Promise.reject(RAW),
      abandonUndo: () => Promise.reject(RAW),
      onUndoStateChanged: () => Promise.resolve(() => undefined),
    };
    render(<UndoPanel actions={actions} />);
    await act(flush);
    for (const name of ["重试", "放弃"]) {
      await act(async () => {
        fireEvent.click(screen.getByRole("button", { name }));
        await flush();
      });
      expect(screen.getByText("操作没有成功，请稍后再试。")).toBeTruthy();
      expect(screen.getByRole("button", { name }).hasAttribute("disabled")).toBe(false);
    }
    expectNoRawError();
  });
});
