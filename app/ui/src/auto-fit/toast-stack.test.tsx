// 撤销提示叠放（ADR 0011 第 3 节）：最多两条，新的在下、旧的在上，各自倒计时到自己的截止时刻；
// 旧的一条改写“已有新的适配”、无撤销按钮、悬停不再延长；第三条到来时移出最旧的非失败提示；
// 撤销失败的提示不会被挤掉，主窗重试成功或放弃后才收起。全部用受控时钟和模拟后端。
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";

import type { AutoFitToastClient } from "../ipc/m3a-auto-fit-client";
import { MockAutoFitBackend } from "../ipc/m3a-auto-fit-mock";
import type { AutoFitToastSnapshot } from "../ipc/m3a-auto-fit-shapes";
import { ManualClock, flush } from "./test-clock";
import { AutoFitToastController, MAX_STACKED_TOASTS, isToastSurfaceEmpty } from "./toast-controller";
import { ToastView } from "./ToastView";

afterEach(cleanup);

/** 样例提示 toast-1 的签发时刻；有效期到 ISSUED + 10000。 */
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
  };
}

async function setup(wrap?: (client: AutoFitToastClient) => AutoFitToastClient): Promise<Harness> {
  const clock = new ManualClock(ISSUED + 1000);
  const backend = new MockAutoFitBackend({
    nowMs: clock.now,
    schedule: clock.setTimer,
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

function ids(controller: AutoFitToastController): string[] {
  return controller.retainedViews().map((item) => `${item.kind}:${item.toastId}`);
}

/** 当前一轮撤销失败：设下一次结果为失败后点撤销。 */
async function failCurrent(h: Harness): Promise<string> {
  const view = h.controller.view();
  if (view.kind !== "shown") {
    throw new Error(`expected shown, got ${view.kind}`);
  }
  h.backend.setNextUndoOutcome("moved_by_user");
  await step(() => h.controller.clickUndo());
  expect(h.controller.view()).toMatchObject({
    kind: "failed",
    toastId: view.toastId,
  });
  return view.toastId;
}

describe("叠放：控制器", () => {
  it("上限是两条", () => {
    expect(MAX_STACKED_TOASTS).toBe(2);
  });

  it("新适配到来：旧的一条保留为“已取代”，新的一条照常可撤", async () => {
    const h = await setup();
    await step(() => h.backend.fitNewWindow(SIZE));
    expect(ids(h.controller)).toEqual(["superseded:toast-1"]);
    const current = h.controller.view();
    expect(current).toMatchObject({ kind: "shown", fittedSize: SIZE });
    expect(current.kind === "shown" && current.toastId).not.toBe("toast-1");

    await step(() => h.controller.clickUndo());
    expect(h.calls.filter((call) => call.startsWith("undo:"))).toEqual([
      `undo:${current.kind === "shown" ? current.toastId : ""}`,
    ]);
    expect(h.controller.view().kind).toBe("undone");
    // 撤销新的一条不影响旧的一条，它仍跑自己的时间。
    expect(ids(h.controller)).toEqual(["superseded:toast-1"]);
  });

  it("旧的一条跑完自己剩下的时间（截止时刻取自它自己的快照），新的一条不受影响", async () => {
    const h = await setup();
    await advance(h.clock, 3000); // ISSUED + 4000
    await step(() => h.backend.fitNewWindow(SIZE));
    expect(ids(h.controller)).toEqual(["superseded:toast-1"]);

    await advance(h.clock, 5999); // ISSUED + 9999：旧的还差 1 毫秒
    expect(ids(h.controller)).toEqual(["superseded:toast-1"]);
    await advance(h.clock, 1); // ISSUED + 10000：旧的到期
    expect(ids(h.controller)).toEqual([]);
    expect(h.controller.view().kind).toBe("shown");
  });

  it("旧的一条不发悬停：指针停在当前卡片上只延长新的一条", async () => {
    const h = await setup();
    await step(() => h.backend.fitNewWindow(SIZE));
    const current = h.controller.view();
    await step(() => h.controller.pointerEnter());
    const holds = h.calls.filter((call) => call.startsWith("hold:"));
    expect(holds.every((call) => current.kind === "shown" && call.endsWith(`:${current.toastId}`))).toBe(true);
    await advance(h.clock, 9000); // 越过旧的截止时刻
    expect(ids(h.controller)).toEqual([]);
  });

  it("已过期或本来没显示的旧提示不保留", async () => {
    const h = await setup();
    await advance(h.clock, 9500); // toast-1 已到期收起
    expect(h.controller.view().kind).toBe("hidden");
    await step(() => h.backend.fitNewWindow(SIZE));
    expect(ids(h.controller)).toEqual([]);
  });

  it("已撤销收尾中的旧提示不保留", async () => {
    const h = await setup();
    await step(() => h.controller.clickUndo());
    expect(h.controller.view().kind).toBe("undone");
    await step(() => h.backend.fitNewWindow(SIZE));
    expect(ids(h.controller)).toEqual([]);
  });

  it("第三条到来：移出最旧的非失败提示，始终不超过两条", async () => {
    const h = await setup();
    await step(() => h.backend.fitNewWindow(SIZE));
    const second = h.controller.view();
    await step(() => h.backend.fitNewWindow({ width: 900, height: 700 }));
    expect(ids(h.controller)).toEqual([`superseded:${second.kind === "shown" ? second.toastId : ""}`]);
    expect(h.controller.retainedViews().length + 1).toBeLessThanOrEqual(MAX_STACKED_TOASTS);
  });

  it("撤销失败的提示不被挤掉；之后的普通提示在它下面轮换", async () => {
    const h = await setup();
    const failedId = await failCurrent(h);
    await step(() => h.backend.fitNewWindow(SIZE));
    expect(ids(h.controller)).toEqual([`failed:${failedId}`]);

    // 再来一条：失败的留下，被取代的普通提示让位。
    await step(() => h.backend.fitNewWindow({ width: 900, height: 700 }));
    expect(ids(h.controller)).toEqual([`failed:${failedId}`]);
    expect(h.controller.view().kind).toBe("shown");

    // 失败保留态没有截止时刻，时间过去也不收起。
    await advance(h.clock, 120_000);
    expect(ids(h.controller)).toEqual([`failed:${failedId}`]);
  });

  it("保留的失败提示：修订前进的失败推送刷新类别，转 closed 后收起，旧修订忽略", async () => {
    const h = await setup();
    await failCurrent(h);
    const failed = (await h.backend.toastClient().getToastState()).toast;
    expect(failed?.phase).toBe("undo_failed");
    await step(() => h.backend.fitNewWindow(SIZE));
    const base = failed as AutoFitToastSnapshot;

    await step(() =>
      h.controller.applyPush({
        ...base,
        revision: base.revision,
        failureCategory: "unknown",
      }),
    );
    expect(h.controller.retainedViews()[0]).toMatchObject({
      kind: "failed",
      category: "moved_by_user",
    });

    await step(() =>
      h.controller.applyPush({
        ...base,
        revision: base.revision + 1,
        failureCategory: "window_closed",
      }),
    );
    expect(h.controller.retainedViews()[0]).toMatchObject({
      kind: "failed",
      category: "window_closed",
    });
    // 属于保留提示的推送不动当前一轮。
    expect(h.controller.view().kind).toBe("shown");

    await step(() =>
      h.controller.applyPush({
        ...base,
        revision: base.revision + 2,
        phase: "closed",
        failureCategory: undefined,
      }),
    );
    expect(ids(h.controller)).toEqual([]);
    expect(h.controller.view().kind).toBe("shown");
  });

  it("保留的失败提示可以打开适窗，请求带的是那一轮的身份与修订", async () => {
    const h = await setup();
    let opened = 0;
    h.backend.onOpenMain(() => (opened += 1));
    const failedId = await failCurrent(h);
    await step(() => h.backend.fitNewWindow(SIZE));
    await step(() => h.controller.clickOpenMainRetained(failedId));
    expect(h.calls).toContain(`open_main:${failedId}`);
    expect(opened).toBe(1);
    expect(h.controller.retainedViews()[0]).toMatchObject({
      kind: "failed",
      openPending: false,
      sendFailed: false,
    });
  });

  it("保留的失败提示打开适窗没发出去：显示说明，可再点", async () => {
    let failOpen = true;
    const h = await setup((client) => ({
      ...client,
      openMainForUndo: (request) =>
        failOpen ? Promise.reject({ code: "internal", message: "transport" }) : client.openMainForUndo(request),
    }));
    const failedId = await failCurrent(h);
    await step(() => h.backend.fitNewWindow(SIZE));
    await step(() => h.controller.clickOpenMainRetained(failedId));
    expect(h.controller.retainedViews()[0]).toMatchObject({
      kind: "failed",
      sendFailed: true,
      openPending: false,
    });
    expect(h.errors).toContain("open_main_for_undo");
    failOpen = false;
    await step(() => h.controller.clickOpenMainRetained(failedId));
    expect(h.controller.retainedViews()[0]).toMatchObject({
      kind: "failed",
      sendFailed: false,
    });
  });

  it("dispose 后保留提示的定时器不再触发", async () => {
    const h = await setup();
    await step(() => h.backend.fitNewWindow(SIZE));
    let notified = 0;
    h.controller.subscribe(() => (notified += 1));
    h.controller.dispose();
    await advance(h.clock, 20_000);
    expect(notified).toBe(0);
  });

  it("没变化时保留列表的引用不变（可作外部存储快照）", async () => {
    const h = await setup();
    await step(() => h.backend.fitNewWindow(SIZE));
    const first = h.controller.retainedViews();
    await step(() => h.controller.pointerEnter());
    expect(h.controller.retainedViews()).toBe(first);
  });
});

describe("提示全部消失的判定（宿主据此隐藏原生窗口）", () => {
  const hidden = { kind: "hidden" } as const;
  const older = { kind: "superseded", toastId: "toast-1" } as const;
  const failed = {
    kind: "failed",
    toastId: "toast-1",
    category: "unknown",
    openPending: false,
    sendFailed: false,
  } as const;
  const current = {
    kind: "shown",
    toastId: "toast-2",
    fittedSize: null,
    undoPending: false,
    sendFailed: false,
  } as const;

  it("当前一轮收起且没有保留的旧提示，才算全部消失", () => {
    expect(isToastSurfaceEmpty(hidden, [])).toBe(true);
    expect(isToastSurfaceEmpty(current, [])).toBe(false);
    expect(isToastSurfaceEmpty(hidden, [older])).toBe(false);
    expect(isToastSurfaceEmpty(hidden, [failed])).toBe(false);
    expect(isToastSurfaceEmpty(current, [failed])).toBe(false);
  });
});

describe("叠放：视图", () => {
  async function mount() {
    const h = await setup();
    const reports: boolean[] = [];
    render(<ToastView controller={h.controller} exitMs={0} onVisibilityChange={(visible) => reports.push(visible)} />);
    await flush();
    return { ...h, reports };
  }

  it("旧的在上、新的在下；旧的只写“已有新的适配”，只有 ×、没有撤销，不是状态播报区", async () => {
    const h = await mount();
    await step(() => h.backend.fitNewWindow(SIZE));
    const cards = document.querySelectorAll(".toast-stack > .toast-card");
    expect(cards).toHaveLength(2);
    expect(cards[0].getAttribute("data-stacked")).toBe("older");
    expect(cards[0].textContent).toBe("已有新的适配");
    const olderButtons = cards[0].querySelectorAll("button");
    expect(olderButtons).toHaveLength(1);
    expect(olderButtons[0].getAttribute("aria-label")).toBe("关闭这条提示");
    expect(cards[0].getAttribute("role")).toBeNull();
    expect(cards[1].getAttribute("data-phase")).toBe("shown");
    expect(screen.getByRole("status").textContent).toContain("1280 × 900");
    expect(screen.getAllByRole("button", { name: "撤销" })).toHaveLength(1);
  });

  it("指针移到旧卡片上不发悬停", async () => {
    const h = await mount();
    await step(() => h.backend.fitNewWindow(SIZE));
    const older = document.querySelector('[data-stacked="older"]') as HTMLElement;
    const before = h.calls.length;
    await step(() => fireEvent.pointerEnter(older));
    expect(h.calls.slice(before).filter((call) => call.startsWith("hold:"))).toEqual([]);
  });

  it("新的一条先撤销收起、旧的还在：窗口内容仍可见，不报告隐藏；两条都走完才报告隐藏", async () => {
    const h = await mount();
    await advance(h.clock, 3000);
    await step(() => h.backend.fitNewWindow(SIZE));
    await step(() => h.controller.clickUndo());
    await advance(h.clock, 1000); // “已撤销”停留结束，当前一轮收起
    expect(h.controller.view().kind).toBe("hidden");
    expect(document.querySelectorAll(".toast-card")).toHaveLength(1);
    expect(h.reports.at(-1)).toBe(true);

    await advance(h.clock, 6000); // 旧的一条到期
    expect(document.querySelector(".toast-card")).toBeNull();
    expect(h.reports.at(-1)).toBe(false);
  });

  it("新的一条先到期、旧的还在跑：不报告隐藏；旧的到期后才报告", async () => {
    const h = await mount();
    await advance(h.clock, 3000); // ISSUED + 4000，旧的一条还剩 6 秒
    await step(() => h.backend.fitNewWindow(SIZE)); // 新的一条到 ISSUED + 14000
    // 把新的一条提前收起：模拟后端推送它已过期（只有当前一轮受影响）。
    const latest = (await h.backend.toastClient().getToastState()).toast as AutoFitToastSnapshot;
    await step(() =>
      h.controller.applyPush({ ...latest, revision: latest.revision + 1, phase: "expired", held: false }),
    );
    expect(h.controller.view().kind).toBe("hidden");
    expect(document.querySelectorAll(".toast-card")).toHaveLength(1);
    expect(h.reports).not.toContain(false);

    await advance(h.clock, 6000);
    expect(document.querySelector(".toast-card")).toBeNull();
    expect(h.reports.at(-1)).toBe(false);
  });

  it("撤销失败的旧提示留着时，当前一轮到期也不报告隐藏；失败收起后才报告", async () => {
    const h = await mount();
    await failCurrent(h);
    const failed = (await h.backend.toastClient().getToastState()).toast as AutoFitToastSnapshot;
    await step(() => h.backend.fitNewWindow(SIZE));
    await advance(h.clock, 30_000); // 当前一轮早已到期
    expect(h.controller.view().kind).toBe("hidden");
    expect(document.querySelectorAll(".toast-card")).toHaveLength(1);
    expect(h.reports).not.toContain(false);

    await step(() =>
      h.controller.applyPush({ ...failed, revision: failed.revision + 1, phase: "closed", failureCategory: undefined }),
    );
    expect(document.querySelector(".toast-card")).toBeNull();
    expect(h.reports.at(-1)).toBe(false);
  });

  it("保留的失败卡片：失败文案与“打开适窗”，点击打开那一轮", async () => {
    const h = await mount();
    const failedId = await failCurrent(h);
    await step(() => h.backend.fitNewWindow(SIZE));
    const older = document.querySelector('[data-stacked="older"]') as HTMLElement;
    expect(older.getAttribute("data-phase")).toBe("failed");
    expect(older.textContent).toContain("你已经挪过这个窗口");
    await step(() => fireEvent.click(screen.getByRole("button", { name: "打开适窗" })));
    expect(h.calls).toContain(`open_main:${failedId}`);
  });
});
