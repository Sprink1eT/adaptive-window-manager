// PR #180 第三轮复审（基线 5e48753）保留项的回归：首次同步失败后的有限重试、
// 悬停请求的停手条件、主窗撤销处采用命令响应。全部用受控时钟。
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";

import type { AutoFitToastClient } from "../ipc/m3a-auto-fit-client";
import { MockAutoFitBackend, sampleToast } from "../ipc/m3a-auto-fit-mock";
import type { AutoFitToastSnapshot, SetAutoFitToastHoldResponse } from "../ipc/m3a-auto-fit-shapes";
import type { UndoState } from "../ipc/types";
import { ManualClock, flush } from "./test-clock";
import { AutoFitToastController, SYNC_RETRY_DELAYS_MS } from "./toast-controller";
import { ToastHost } from "./ToastHost";
import { UndoPanel } from "./UndoPanel";
import type { MainUndoActions } from "./undo-actions";

afterEach(cleanup);

/** 样例提示的签发时刻；有效期到 ISSUED + 10000。 */
const ISSUED = 1760000001000;
const FAIL = { code: "internal", message: "transport" };
const TOTAL_RETRY_MS = SYNC_RETRY_DELAYS_MS.reduce((sum, ms) => sum + ms, 0);

/**
 * 可编排失败的提示客户端：记录订阅 / 拉取次数和当前存活的监听数；
 * 订阅、拉取按脚本依次失败或成功，拉取也可以挂起由测试手动送达。
 */
function scripted(backend: MockAutoFitBackend, plan: { subscribe?: boolean[]; pull?: ("ok" | "fail" | "hold")[] }) {
  const base = backend.toastClient();
  const stats = { subscribes: 0, pulls: 0, liveListeners: 0 };
  const heldPulls: (() => void)[] = [];
  const client: AutoFitToastClient = {
    ...base,
    onToastChanged: (handler) => {
      const ok = plan.subscribe?.[stats.subscribes] ?? true;
      stats.subscribes += 1;
      if (!ok) {
        return Promise.reject(FAIL);
      }
      stats.liveListeners += 1;
      return base.onToastChanged(handler).then((stop) => () => {
        stats.liveListeners -= 1;
        stop();
      });
    },
    getToastState: () => {
      const mode = plan.pull?.[stats.pulls] ?? "ok";
      stats.pulls += 1;
      if (mode === "fail") {
        return Promise.reject(FAIL);
      }
      if (mode === "hold") {
        // 先取下当时的快照，送达时间由测试决定：模拟“迟到的旧拉取结果”。
        const snapshot = base.getToastState();
        return new Promise((resolve) => heldPulls.push(() => void snapshot.then(resolve)));
      }
      return base.getToastState();
    },
  };
  return { client, stats, heldPulls };
}

function setup(options: { initialToast?: AutoFitToastSnapshot | null } = {}) {
  const clock = new ManualClock(ISSUED + 500);
  const backend = new MockAutoFitBackend({ nowMs: clock.now, schedule: clock.setTimer, ...options });
  return { clock, backend };
}

function mountHost(client: AutoFitToastClient, clock: ManualClock) {
  const reports: boolean[] = [];
  const errors: string[] = [];
  const host = render(
    <ToastHost
      client={client}
      now={clock.now}
      setTimer={clock.setTimer}
      onVisibilityChange={(visible) => reports.push(visible)}
    />,
  );
  return { reports, errors, host };
}

async function advance(clock: ManualClock, ms: number): Promise<void> {
  await act(async () => {
    clock.advance(ms);
    await flush();
  });
}

describe("保留项 1：首次同步失败后的有限重试", () => {
  it("重试常量：4 次、退避翻倍，总时长长于一条提示的 10 秒寿命", () => {
    expect(SYNC_RETRY_DELAYS_MS).toEqual([1000, 2000, 4000, 8000]);
    expect(TOTAL_RETRY_MS).toBeGreaterThan(10000);
  });

  it("订阅失败两次后成功：按退避重试，恢复后只有一个监听，同步后报告一次“可见”", async () => {
    const { clock, backend } = setup();
    const { client, stats } = scripted(backend, { subscribe: [false, false, true] });
    const { reports } = mountHost(client, clock);
    await act(flush);
    expect(stats).toMatchObject({ subscribes: 1, pulls: 0 });
    await advance(clock, 999);
    expect(stats.subscribes).toBe(1); // 不提前重试
    await advance(clock, 1);
    expect(stats.subscribes).toBe(2);
    await advance(clock, 2000);
    expect(stats).toMatchObject({ subscribes: 3, pulls: 1, liveListeners: 1 });
    expect(screen.getByRole("status").textContent).toContain("820 × 640");
    expect(reports).toEqual([true]);
    await advance(clock, TOTAL_RETRY_MS);
    expect(stats).toMatchObject({ subscribes: 3, pulls: 1, liveListeners: 1 });
  });

  it("首次拉取失败：只重试拉取，不重复订阅", async () => {
    const { clock, backend } = setup();
    const { client, stats } = scripted(backend, { pull: ["fail", "ok"] });
    const { reports } = mountHost(client, clock);
    await act(flush);
    expect(reports).toEqual([]);
    await advance(clock, 1000);
    expect(stats).toMatchObject({ subscribes: 1, pulls: 2, liveListeners: 1 });
    expect(reports).toEqual([true]);
  });

  it("卸载时取消等待中的重试，监听也一并释放", async () => {
    const { clock, backend } = setup();
    const { client, stats } = scripted(backend, { pull: ["fail", "ok"] });
    const { host } = mountHost(client, clock);
    await act(flush);
    host.unmount();
    await advance(clock, TOTAL_RETRY_MS);
    expect(stats).toMatchObject({ subscribes: 1, pulls: 1, liveListeners: 0 });
  });

  it("重试等待期间来了推送：保留推送并拉取宿主代次", async () => {
    const { clock, backend } = setup({ initialToast: null });
    const { client, stats } = scripted(backend, { pull: ["fail"] });
    const { reports } = mountHost(client, clock);
    await act(flush);
    await act(async () => {
      backend.fitNewWindow({ width: 1024, height: 768 });
      await flush();
    });
    expect(reports).toEqual([true]);
    await advance(clock, TOTAL_RETRY_MS);
    expect(stats.pulls).toBe(2);
  });

  it("重试拉取在途时来了新提示：迟到的旧拉取结果不覆盖新提示", async () => {
    const { clock, backend } = setup();
    const { client, stats, heldPulls } = scripted(backend, { pull: ["fail", "hold"] });
    mountHost(client, clock);
    await act(flush);
    await advance(clock, 1000); // 第二次拉取发出（取到的是旧的第一条）并挂起
    expect(stats.pulls).toBe(2);
    await act(async () => {
      backend.fitNewWindow({ width: 1024, height: 768 });
      await flush();
    });
    await act(async () => {
      heldPulls.shift()!();
      await flush();
    });
    expect(screen.getByRole("status").textContent).toContain("1024 × 768");
  });

  it("拉取重试用尽：不报告隐藏、不伪造空结果；监听仍在，之后的推送照常同步", async () => {
    const { clock, backend } = setup({ initialToast: null });
    const { client, stats } = scripted(backend, { pull: ["fail", "fail", "fail", "fail", "fail", "ok"] });
    const errors: string[] = [];
    const controller = new AutoFitToastController({
      client,
      now: clock.now,
      setTimer: clock.setTimer,
      onError: (operation) => errors.push(operation),
    });
    await controller.start();
    for (const ms of SYNC_RETRY_DELAYS_MS) {
      clock.advance(ms);
      await flush();
    }
    clock.advance(60000);
    await flush();
    expect(stats.pulls).toBe(1 + SYNC_RETRY_DELAYS_MS.length);
    expect(controller.isSynced()).toBe(false);
    expect(errors.at(-1)).toBe("sync_retry_exhausted");
    backend.fitNewWindow({ width: 1024, height: 768 });
    await flush();
    expect(controller.isSynced()).toBe(true);
    expect(controller.view()).toMatchObject({ kind: "shown" });
    controller.dispose();
  });

  it("订阅重试用尽：没有监听，不报告任何可见性", async () => {
    const { clock, backend } = setup();
    const { client, stats } = scripted(backend, { subscribe: [false, false, false, false, false, true] });
    const { reports } = mountHost(client, clock);
    await act(flush);
    for (const ms of SYNC_RETRY_DELAYS_MS) {
      await advance(clock, ms);
    }
    await advance(clock, 60000);
    expect(stats).toMatchObject({ subscribes: 1 + SYNC_RETRY_DELAYS_MS.length, pulls: 0, liveListeners: 0 });
    expect(reports).toEqual([]);
  });
});

describe("保留项 3：悬停请求的停手条件", () => {
  async function hovering(respond: (count: number) => Promise<SetAutoFitToastHoldResponse>) {
    const clock = new ManualClock(ISSUED + 1000);
    const backend = new MockAutoFitBackend({ nowMs: clock.now, schedule: null });
    const holds: string[] = [];
    const errors: string[] = [];
    const controller = new AutoFitToastController({
      client: {
        ...backend.toastClient(),
        setToastHold: (request) => {
          holds.push(request.action);
          return respond(holds.length);
        },
      },
      now: clock.now,
      setTimer: clock.setTimer,
      onError: (operation) => errors.push(operation),
    });
    await controller.start();
    await flush();
    return { controller, holds, errors };
  }

  it("连续两次 stale_state 后停手；之后同一轮的新修订也不再自动发；重新进入才再试", async () => {
    const t = await hovering(() => Promise.resolve({ result: "stale_state", toast: sampleToast() }));
    t.controller.pointerEnter();
    await flush();
    expect(t.holds).toEqual(["hold", "hold"]);
    t.controller.applyPush({ ...sampleToast(), revision: 2, changedAtMs: ISSUED + 900 });
    await flush();
    expect(t.holds).toEqual(["hold", "hold"]);
    expect(t.controller.inspect().pendingHoverAction).toBeNull();
    t.controller.pointerLeave();
    t.controller.pointerEnter();
    await flush();
    expect(t.holds.length).toBe(4);
  });

  it("hold 传输失败后停手：不重发，同一轮的新修订也不触发；提示照常显示", async () => {
    const t = await hovering(() => Promise.reject(FAIL));
    t.controller.pointerEnter();
    await flush();
    expect(t.holds).toEqual(["hold"]);
    expect(t.errors).toEqual(["set_auto_fit_toast_hold"]);
    t.controller.applyPush({ ...sampleToast(), revision: 2, changedAtMs: ISSUED + 900 });
    await flush();
    expect(t.holds).toEqual(["hold"]);
    expect(t.controller.view()).toMatchObject({ kind: "shown", toastId: "toast-1" });
  });
});

describe("保留项 3：主窗撤销处采用命令响应", () => {
  function state(phase: UndoState["phase"]): UndoState {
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

  /** 首次拉取给出 retry_required；命令之后的补拉一直挂起、也没有推送，界面只能靠命令响应变化。 */
  function onlyResponse() {
    let pulls = 0;
    let respond: ((value: { undoState: UndoState }) => void) | null = null;
    const actions: MainUndoActions = {
      getUndoState: () => {
        pulls += 1;
        return pulls === 1 ? Promise.resolve(state("retry_required")) : new Promise(() => undefined);
      },
      retryUndo: () =>
        new Promise((resolve) => {
          respond = resolve;
        }),
      abandonUndo: () => Promise.reject(FAIL),
      onUndoStateChanged: () => Promise.resolve(() => undefined),
    };
    return { actions, respond: (s: UndoState) => respond!({ undoState: s }) };
  }

  it("重试响应为恢复中：撤销处显示“正在撤销”", async () => {
    const t = onlyResponse();
    render(<UndoPanel actions={t.actions} />);
    await act(flush);
    fireEvent.click(screen.getByRole("button", { name: "重试" }));
    await act(async () => {
      t.respond(state("restoring"));
      await flush();
    });
    expect(screen.getByText("正在撤销")).toBeTruthy();
  });

  it("重试响应为 idle：撤销处收起", async () => {
    const t = onlyResponse();
    render(<UndoPanel actions={t.actions} />);
    await act(flush);
    fireEvent.click(screen.getByRole("button", { name: "重试" }));
    await act(async () => {
      t.respond(state("idle"));
      await flush();
    });
    expect(screen.queryByRole("heading")).toBeNull();
  });
});
