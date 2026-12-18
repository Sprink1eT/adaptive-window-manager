// #214 提示卡悬停暂停、逐卡关闭与提示面租约：受控时钟 + 模拟后端。
// 当前卡的暂停由后端算（这里用模拟后端），旧卡被取代后由前端本地接着算，不发命令。
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";

import type { AutoFitToastClient } from "../ipc/m3a-auto-fit-client";
import { MockAutoFitBackend, sampleToast } from "../ipc/m3a-auto-fit-mock";
import type { AutoFitToastSnapshot, DismissAutoFitToastResponse } from "../ipc/m3a-auto-fit-shapes";
import { ManualClock, flush } from "./test-clock";
import { AutoFitToastController, type RetainedView } from "./toast-controller";
import { ToastView } from "./ToastView";

afterEach(cleanup);

const ISSUED = 1760000001000;
const SIZE = { width: 1280, height: 900 };

interface Harness {
  clock: ManualClock;
  backend: MockAutoFitBackend;
  controller: AutoFitToastController;
  calls: string[];
  errors: string[];
}

function spyClient(client: AutoFitToastClient, calls: string[]): AutoFitToastClient {
  return {
    getToastState: () => (calls.push("get"), client.getToastState()),
    undoToast: (request) => (calls.push(`undo:${request.toastId}`), client.undoToast(request)),
    setToastHold: (request) => (calls.push(`hold:${request.action}:${request.toastId}`), client.setToastHold(request)),
    openMainForUndo: (request) => (calls.push(`open_main:${request.toastId}`), client.openMainForUndo(request)),
    reportToastSurfaceEmpty: (request) => (calls.push("report_empty"), client.reportToastSurfaceEmpty(request)),
    onToastChanged: (handler) => client.onToastChanged(handler),
    dismissToast: (request) => (
      calls.push(`dismiss:${request.toastId}@${request.expectedRevision}`), client.dismissToast!(request)
    ),
    renewToastSurfaceLease: (request) => (calls.push("lease"), client.renewToastSurfaceLease!(request)),
  };
}

async function setup(wrap?: (client: AutoFitToastClient) => AutoFitToastClient): Promise<Harness> {
  const clock = new ManualClock(ISSUED + 1000);
  const backend = new MockAutoFitBackend({
    nowMs: clock.now,
    schedule: clock.setTimer,
    initialToast: { ...sampleToast(), lifetimeMs: 10000 },
  });
  const calls: string[] = [];
  const errors: string[] = [];
  const base = spyClient(backend.toastClient(), calls);
  const controller = new AutoFitToastController({
    client: wrap === undefined ? base : wrap(base),
    now: clock.now,
    setTimer: clock.setTimer,
    undoneHoldMs: 1000,
    fadeMs: 0,
    onError: (operation) => errors.push(operation),
  });
  await controller.start();
  await flush();
  return { clock, backend, controller, calls, errors };
}

async function advance(clock: ManualClock, ms: number): Promise<void> {
  await act(async () => {
    clock.advance(ms);
    await flush();
  });
}

async function step(action: () => unknown): Promise<void> {
  await act(async () => {
    action();
    await flush();
  });
}

function older(controller: AutoFitToastController, toastId = "toast-1"): RetainedView | undefined {
  return controller.retainedViews().find((item) => item.toastId === toastId);
}

function olderExpires(controller: AutoFitToastController, toastId = "toast-1"): number | undefined {
  const item = older(controller, toastId);
  return item?.kind === "superseded" ? item.countdown?.expiresAtMs : undefined;
}

async function failCurrent(h: Harness): Promise<void> {
  h.backend.setNextUndoOutcome("window_closed");
  await step(() => h.controller.clickUndo());
  expect(h.controller.view().kind).toBe("failed");
}

describe("旧卡在本地暂停（#214）", () => {
  for (const [leaveAfter, expected] of [
    [29999, ISSUED + 1000 + 29999 + 9000],
    [30000, ISSUED + 40000],
    [30001, ISSUED + 40000],
  ] as const) {
    it(`进入后 ${leaveAfter} ms 离开：截止为 ${expected - ISSUED} ms，且不发命令`, async () => {
      const h = await setup();
      await step(() => h.backend.fitNewWindow(SIZE));
      expect(older(h.controller)?.kind).toBe("superseded");
      await step(() => h.controller.pointerEnterRetained("toast-1"));
      expect(olderExpires(h.controller)).toBe(ISSUED + 40000);
      await advance(h.clock, leaveAfter);
      await step(() => h.controller.pointerLeaveRetained("toast-1"));
      expect(olderExpires(h.controller)).toBe(expected);
      expect(h.calls.filter((call) => call.startsWith("hold:"))).toEqual([]);
      await advance(h.clock, expected - h.clock.nowMs - 1);
      expect(older(h.controller)).toBeDefined();
      await advance(h.clock, 1);
      expect(older(h.controller)).toBeUndefined();
    });
  }

  it("被取代时仍在暂停：沿用原暂停起点和 30 秒上限，重复进入不续期", async () => {
    const h = await setup();
    await step(() => h.controller.pointerEnter());
    expect(h.calls).toContain("hold:hold:toast-1");
    await advance(h.clock, 5000);
    await step(() => h.backend.fitNewWindow(SIZE));
    const item = older(h.controller);
    expect(item).toMatchObject({
      kind: "superseded",
      countdown: {
        lifetimeMs: 10000,
        expiresAtMs: ISSUED + 40000,
        hold: { startedAtMs: ISSUED + 1000, resumeAtMs: ISSUED + 31000, remainingMs: 9000 },
      },
    });
    await advance(h.clock, 14000);
    await step(() => h.controller.pointerEnterRetained("toast-1"));
    expect(olderExpires(h.controller)).toBe(ISSUED + 40000);
    // 暂停满 30 秒后再进入也不续期。
    await advance(h.clock, 12000);
    await step(() => h.controller.pointerEnterRetained("toast-1"));
    expect(olderExpires(h.controller)).toBe(ISSUED + 40000);
    await advance(h.clock, ISSUED + 40000 - h.clock.nowMs);
    expect(older(h.controller)).toBeUndefined();
  });

  it("两张卡来回切换：旧卡只改本地时间线，新卡才发悬停命令", async () => {
    const h = await setup();
    await advance(h.clock, 2000);
    await step(() => h.backend.fitNewWindow(SIZE));
    await step(() => h.controller.pointerEnterRetained("toast-1"));
    await advance(h.clock, 1000);
    await step(() => h.controller.pointerLeaveRetained("toast-1"));
    await step(() => h.controller.pointerEnter());
    // 旧卡剩 7 秒时开始暂停，1 秒后离开：截止 = 离开时刻 + 7 秒。
    expect(olderExpires(h.controller)).toBe(h.clock.nowMs + 7000);
    expect(h.calls.filter((call) => call.startsWith("hold:"))).toEqual(["hold:hold:toast-2"]);
    await step(() => h.controller.pointerLeave());
    await step(() => h.controller.pointerEnterRetained("toast-1"));
    expect(h.calls.filter((call) => call.startsWith("hold:"))).toEqual(["hold:hold:toast-2", "hold:release:toast-2"]);
  });

  it("失败卡没有倒计时，当前卡有", async () => {
    const h = await setup();
    expect(h.controller.view()).toMatchObject({ kind: "shown", countdown: { lifetimeMs: 10000 } });
    await failCurrent(h);
    expect(h.controller.view()).not.toHaveProperty("countdown");
  });
});

describe("逐卡关闭（#214）", () => {
  it("关当前卡：立即本地移除并发关闭命令；迟到的旧快照不让它重现；空面报告用新水位", async () => {
    const h = await setup();
    const shownRev1 = (await h.backend.toastClient().getToastState()).toast as AutoFitToastSnapshot;
    await step(() => h.controller.dismissCurrent());
    expect(h.controller.view().kind).toBe("hidden");
    expect(h.calls).toContain("dismiss:toast-1@1");
    expect((await h.backend.toastClient().getToastState()).toast).toMatchObject({
      phase: "expired",
      dismissed: true,
      revision: 2,
    });
    await step(() => h.controller.applyPush(shownRev1));
    expect(h.controller.view().kind).toBe("hidden");
    await step(() => h.controller.reportSurfaceEmpty());
    expect(h.calls).toContain("report_empty");
    expect(h.backend.surfaceHiddenCount).toBe(1);
  });

  it("悬停中关当前卡也照样关闭", async () => {
    const h = await setup();
    await step(() => h.controller.pointerEnter());
    await step(() => h.controller.dismissCurrent());
    expect(h.controller.view().kind).toBe("hidden");
    expect(h.calls).toContain("dismiss:toast-1@2");
  });

  it("关旧普通卡：只在本地移除，不发命令", async () => {
    const h = await setup();
    await step(() => h.backend.fitNewWindow(SIZE));
    await step(() => h.controller.dismissRetained("toast-1"));
    expect(older(h.controller)).toBeUndefined();
    expect(h.calls.some((call) => call.startsWith("dismiss:"))).toBe(false);
    expect(h.controller.view()).toMatchObject({ kind: "shown", toastId: "toast-2" });
  });

  it.each(["button", "controller"])("撤销在途时同一卡不能关闭（%s）", async (entry) => {
    let finishUndo!: () => void;
    let consumed: AutoFitToastSnapshot | undefined;
    let restoring = false;
    const h = await setup((base) => ({
      ...base,
      onToastChanged: (handler) => base.onToastChanged((snapshot) => {
        if (restoring && snapshot.phase === "consumed") {
          consumed = snapshot;
        } else if (!restoring || snapshot.phase !== "undo_failed") {
          handler(snapshot);
        }
      }),
      undoToast: (request) => {
        restoring = true;
        const result = base.undoToast(request);
        return new Promise((resolve, reject) => {
          finishUndo = () => {
            restoring = false;
            result.then(resolve, reject);
          };
        });
      },
      // 模拟原生服务已消费撤销、恢复仍未收尾时对关闭命令的判定。
      dismissToast: async (request) => {
        if (restoring && consumed?.toastId === request.toastId) {
          h.calls.push(`dismiss:${request.toastId}@${request.expectedRevision}`);
          return { result: "already_ended", toast: consumed };
        }
        return base.dismissToast!(request);
      },
    }));
    await step(() => h.backend.fitNewWindow(SIZE));
    h.backend.setNextUndoOutcome("window_closed");
    render(<ToastView controller={h.controller} exitMs={0} now={h.clock.now} setTimer={h.clock.setTimer} />);
    const closeButtons = () => screen.getAllByRole<HTMLButtonElement>("button", { name: "关闭这条提示" });
    await step(() => fireEvent.click(screen.getByRole("button", { name: "撤销" })));
    expect(consumed).toMatchObject({ toastId: "toast-2", phase: "consumed" });
    expect(h.controller.view()).toMatchObject({ kind: "shown", toastId: "toast-2", undoPending: true });

    const [olderClose, currentClose] = closeButtons();
    expect(olderClose.disabled).toBe(false);
    expect.soft(currentClose.disabled).toBe(true);
    await step(() => fireEvent.click(olderClose));
    expect(older(h.controller)).toBeUndefined();
    await step(() => entry === "button" ? fireEvent.click(currentClose) : h.controller.dismissCurrent());
    expect.soft(h.calls.filter((call) => call.startsWith("dismiss:"))).toEqual([]);

    await step(finishUndo);
    expect(h.controller.view()).toMatchObject({ kind: "failed", toastId: "toast-2" });
    const [failedClose] = closeButtons();
    expect(failedClose.disabled).toBe(false);
    await step(() => fireEvent.click(failedClose));
    expect(h.calls.filter((call) => call.startsWith("dismiss:"))).toEqual(["dismiss:toast-2@3"]);
    expect((await h.backend.undoActions().getUndoState()).phase).toBe("retry_required");
    await step(() => h.controller.reportSurfaceEmpty());
    expect(h.backend.surfaceHiddenCount).toBe(1);
  });

  it("关当前失败卡：发关闭命令，主窗撤销记录保留，提示面可以隐藏", async () => {
    const h = await setup();
    await failCurrent(h);
    await step(() => h.controller.dismissCurrent());
    expect(h.controller.view().kind).toBe("hidden");
    expect(h.calls).toContain("dismiss:toast-1@3");
    expect((await h.backend.undoActions().getUndoState()).phase).toBe("retry_required");
    await step(() => h.controller.reportSurfaceEmpty());
    expect(h.backend.surfaceHiddenCount).toBe(1);
  });

  it("关叠放里的失败卡：用那张卡自己的修订发命令，之后的重试失败不让它重现", async () => {
    const h = await setup();
    await failCurrent(h);
    await step(() => h.backend.fitNewWindow(SIZE));
    expect(older(h.controller)?.kind).toBe("failed");
    await step(() => h.controller.dismissRetained("toast-1"));
    expect(older(h.controller)).toBeUndefined();
    expect(h.calls).toContain("dismiss:toast-1@3");
    expect((await h.backend.undoActions().getUndoState()).phase).toBe("retry_required");
    h.backend.setNextUndoOutcome("window_closed");
    await step(() => h.backend.undoActions().retryUndo().catch(() => undefined));
    expect(older(h.controller)).toBeUndefined();
  });

  it("“已撤销”不响应关闭", async () => {
    const h = await setup();
    await step(() => h.controller.clickUndo());
    expect(h.controller.view().kind).toBe("undone");
    await step(() => h.controller.dismissCurrent());
    expect(h.controller.view().kind).toBe("undone");
    expect(h.calls.some((call) => call.startsWith("dismiss:"))).toBe(false);
  });

  it("stale_state 且同一卡仍未关闭：按新修订补发一次，最多两次", async () => {
    let sent = 0;
    const h = await setup((base) => ({
      ...base,
      dismissToast: async (request) => {
        sent += 1;
        const current = (await base.getToastState()).toast as AutoFitToastSnapshot;
        const response: DismissAutoFitToastResponse = {
          result: "stale_state",
          toast: { ...current, revision: request.expectedRevision + 1 },
        };
        return response;
      },
    }));
    await step(() => h.controller.dismissCurrent());
    expect(sent).toBe(2);
    expect(h.controller.view().kind).toBe("hidden");
  });

  it("关闭命令失败：只在本地移除，之后不再发", async () => {
    let sent = 0;
    const h = await setup((base) => ({
      ...base,
      dismissToast: () => {
        sent += 1;
        return Promise.reject(new Error("not registered"));
      },
    }));
    await step(() => h.controller.dismissCurrent());
    expect(h.controller.view().kind).toBe("hidden");
    expect(h.errors).toContain("dismiss_auto_fit_toast");
    await step(() => h.backend.fitNewWindow(SIZE));
    await step(() => h.controller.dismissCurrent());
    expect(sent).toBe(1);
    expect(h.controller.view().kind).toBe("hidden");
  });
});

describe("提示面租约（#214）", () => {
  it("有卡时每 10 秒续一次，提示面变空后停止", async () => {
    const h = await setup();
    await step(() => h.controller.pointerEnter()); // 截止推到签发后 40 秒
    await advance(h.clock, 25000);
    expect(h.calls.filter((call) => call === "lease")).toHaveLength(2);
    await advance(h.clock, ISSUED + 40000 - h.clock.nowMs);
    expect(h.controller.view().kind).toBe("hidden");
    const sent = h.calls.filter((call) => call === "lease").length;
    await advance(h.clock, 60000);
    expect(h.calls.filter((call) => call === "lease")).toHaveLength(sent);
  });

  it("只剩旧卡时续租让后端推迟兜底", async () => {
    const h = await setup();
    await step(() => h.backend.fitNewWindow(SIZE));
    await step(() => h.controller.pointerEnterRetained("toast-1"));
    await step(() => h.controller.dismissCurrent()); // 最新一轮关闭，兜底布防
    expect(h.backend.fallbackDeadlineMs).not.toBeNull();
    await advance(h.clock, 10000);
    expect(h.backend.leaseRenewedCount).toBe(1);
    expect(h.backend.fallbackDeadlineMs).toBeGreaterThanOrEqual(h.clock.nowMs + 15000);
  });

  it("续租失败一次即停用，不重试", async () => {
    let sent = 0;
    const h = await setup((base) => ({
      ...base,
      renewToastSurfaceLease: () => {
        sent += 1;
        return Promise.reject(new Error("not registered"));
      },
    }));
    await step(() => h.controller.pointerEnter());
    for (let i = 0; i < 3; i += 1) {
      await advance(h.clock, 10000);
    }
    expect(sent).toBe(1);
    expect(h.errors).toContain("renew_toast_surface_lease");
  });
});

describe("提示卡视图（#214）", () => {
  async function mount(h: Harness) {
    await act(async () => {
      render(<ToastView controller={h.controller} exitMs={0} now={h.clock.now} setTimer={h.clock.setTimer} />);
      await flush();
    });
  }

  it("每张卡都有可聚焦的 ×，点它关闭，不抢焦点；倒计时条悬停时冻结", async () => {
    const h = await setup();
    await mount(h);
    const close = screen.getByRole("button", { name: "关闭这条提示" });
    expect(close.tagName).toBe("BUTTON");
    expect(close.getAttribute("type")).toBe("button");
    expect(document.querySelector(".toast-countdown")?.getAttribute("data-frozen")).toBeNull();
    await step(() => fireEvent.pointerEnter(screen.getByRole("status")));
    expect(document.querySelector(".toast-countdown")?.getAttribute("data-frozen")).toBe("true");
    // 暂停满 30 秒后接着走。
    await advance(h.clock, 30000);
    expect(document.querySelector(".toast-countdown")?.getAttribute("data-frozen")).toBeNull();
    await step(() => fireEvent.click(close));
    expect(h.calls).toContain("dismiss:toast-1@2");
    expect(screen.queryByRole("status")).toBeNull();
    expect(document.activeElement).toBe(document.body);
  });

  it("叠放：旧普通卡与失败卡都有 ×，失败卡没有倒计时条", async () => {
    const h = await setup();
    await failCurrent(h);
    await step(() => h.backend.fitNewWindow(SIZE));
    await mount(h);
    expect(screen.getAllByRole("button", { name: "关闭这条提示" })).toHaveLength(2);
    const failedCard = document.querySelector('[data-stacked="older"][data-phase="failed"]');
    expect(failedCard?.querySelector(".toast-countdown")).toBeNull();
    const current = screen.getByRole("status");
    expect(current.querySelector(".toast-countdown")).not.toBeNull();
  });

  it("旧普通卡响应悬停：只在本地暂停，倒计时条冻结", async () => {
    const h = await setup();
    await step(() => h.backend.fitNewWindow(SIZE));
    await mount(h);
    const olderCard = document.querySelector('[data-stacked="older"]') as HTMLElement;
    await step(() => fireEvent.pointerEnter(olderCard));
    expect(olderCard.querySelector(".toast-countdown")?.getAttribute("data-frozen")).toBe("true");
    expect(h.calls.filter((call) => call.startsWith("hold:"))).toEqual([]);
  });
});
