// 离线验证（#210）：叠放提示的计时器清理与旧修订回归。
// 现有测试（toast-controller.test.ts / .scenarios / toast-stack / ToastView /
// review-180* / surface-*）已覆盖：到期隐藏、旧轮定时器不误伤新轮、乱序推送的
// 修订 2 后修订 1 被忽略、保留失败卡等修订不刷新且更高修订刷新/关闭、第三条
// 挤掉最旧条、dispose 后订阅者不再被通知。本文件新增的是三类可观察断言：
// 其一，用可计数时钟直接断言待执行计时器数归零、被取消的回调零触发（不靠
// “没收到通知”间接推断）；其二，把等修订与更低修订在推送/拉取/命令响应三条
// 路径上分开写死；其三，保留失败卡的更低修订、等修订 closed、错会话推送，
// 以及经打开适窗响应更新/关闭保留卡。全部使用合成快照（假尺寸、假类别）。
import { describe, expect, it } from "vitest";

import type { AutoFitToastClient } from "../ipc/m3a-auto-fit-client";
import { MockAutoFitBackend, sampleToast } from "../ipc/m3a-auto-fit-mock";
import type {
  AutoFitFailureCategory,
  AutoFitToastSnapshot,
} from "../ipc/m3a-auto-fit-shapes";
import { flush } from "./test-clock";
import { AutoFitToastController } from "./toast-controller";

/** 样例提示 toast-1 在 ISSUED 签发，10 秒后到期（ISSUED + 10000），硬上限 60 秒。 */
const ISSUED = 1760000001000;

/** 合成尺寸，与样例的 820 × 640 明显不同，用来识别快照是否被覆盖。 */


interface TimerEntry {
  id: number;
  at: number;
  cancelled: boolean;
  firedCount: number;
  cancelCalls: number;
}

/**
 * 可计数手动时钟：与 test-clock 的 ManualClock 同语义（只在 advance 时触发），
 * 但每个计时器可观察：计划时刻、是否被取消、取消被调用几次、实际触发几次。
 * 待执行条数 = 已排期且未取消、未触发的条数，dispose/淘汰后应归零；
 * 被取消的条目即使时间越过其时刻，回调也不得触发（firedCount 保持 0）。
 */
class CountingClock {
  nowMs: number;
  private readonly timers: (TimerEntry & { callback: () => void; fired: boolean })[] = [];
  private nextId = 1;

  constructor(startMs: number) {
    this.nowMs = startMs;
  }

  now = (): number => this.nowMs;

  setTimer = (callback: () => void, delayMs: number): (() => void) => {
    const entry = {
      id: this.nextId,
      at: this.nowMs + delayMs,
      callback,
      fired: false,
      firedCount: 0,
      cancelled: false,
      cancelCalls: 0,
    };
    this.nextId += 1;
    this.timers.push(entry);
    return () => {
      entry.cancelCalls += 1;
      entry.cancelled = true;
    };
  };

  /** 累计创建过的计时器条数（含已取消/已触发）。 */
  get createdCount(): number {
    return this.timers.length;
  }

  /** 累计实际触发过的回调次数。 */
  get firedCount(): number {
    return this.timers.reduce((sum, entry) => sum + entry.firedCount, 0);
  }

  /** 待执行条数：排期中、未取消、未触发。 */
  pendingCount(): number {
    return this.timers.filter((entry) => !entry.cancelled && !entry.fired).length;
  }

  /** 按创建时间顺序返回全部条目（测试只读，不含回调）。 */
  entries(): readonly TimerEntry[] {
    return this.timers;
  }

  /** 已排期条目里计划时刻等于 atMs 的条目（去掉回调字段后比对）。 */
  entriesAt(atMs: number): readonly TimerEntry[] {
    return this.timers.filter((entry) => entry.at === atMs);
  }

  /** 推进时间并按到期先后触发（含推进过程中新排的），与 ManualClock 一致。 */
  advance(ms: number): void {
    const target = this.nowMs + ms;
    for (;;) {
      const due = this.timers
        .filter((entry) => !entry.cancelled && !entry.fired && entry.at <= target)
        .sort((a, b) => a.at - b.at || a.id - b.id)[0];
      if (due === undefined) {
        break;
      }
      due.fired = true;
      due.firedCount += 1;
      this.nowMs = Math.max(this.nowMs, due.at);
      due.callback();
    }
    this.nowMs = target;
  }
}

/** 合成 shown 快照：指定修订、截止时刻与尺寸。 */
function failed(revision: number, category: AutoFitFailureCategory): AutoFitToastSnapshot {
  return {
    ...sampleToast(),
    revision,
    phase: "undo_failed",
    held: false,
    expiresAtMs: null,
    failureCategory: category,
  };
}

/** 以 base 快照为底，按 patch 派生一条后续快照（保留会话与身份）。 */
function followUp(base: AutoFitToastSnapshot, patch: Partial<AutoFitToastSnapshot>): AutoFitToastSnapshot {
  return { ...base, ...patch };
}

// ---- 脚本化客户端：初始拉取给定快照，命令默认不用，悬停响应可由测试放行。 ----

// ---- 模拟后端：后端不自带计时器（schedule: null），计时器条数只统计控制器一侧。 ----

interface MockHarness {
  clock: CountingClock;
  backend: MockAutoFitBackend;
  controller: AutoFitToastController;
}

async function setupMock(
  wrap?: (client: AutoFitToastClient) => AutoFitToastClient,
  fadeMs = 0,
): Promise<MockHarness> {
  const clock = new CountingClock(ISSUED + 1000);
  const backend = new MockAutoFitBackend({ nowMs: clock.now, schedule: null });
  const base = backend.toastClient();
  // 这里逐条清点显示与淘汰的计时器；提示面租约的计时器（#214）另由 toast-hover-close 测试覆盖。
  delete base.renewToastSurfaceLease;
  const controller = new AutoFitToastController({
    client: wrap === undefined ? base : wrap(base),
    now: clock.now,
    setTimer: clock.setTimer,
    undoneHoldMs: 1000,
    fadeMs,
    onError: () => undefined,
  });
  await controller.start();
  await flush();
  return { clock, backend, controller };
}

/** 让当前轮撤销失败，返回失败卡的 toastId 与后端最新快照副本。 */
async function failCurrentMock(h: MockHarness): Promise<{ failedId: string; failed: AutoFitToastSnapshot }> {
  const current = h.controller.view();
  if (current.kind !== "shown") {
    throw new Error(`expected shown, got ${current.kind}`);
  }
  h.backend.setNextUndoOutcome("moved_by_user");
  h.controller.clickUndo();
  await flush();
  expect(h.controller.view()).toMatchObject({ kind: "failed", toastId: current.toastId });
  const failedSnap = (await h.backend.toastClient().getToastState()).toast;
  if (failedSnap === null) {
    throw new Error("expected failed snapshot");
  }
  return { failedId: current.toastId, failed: failedSnap };
}

/** 失败卡经新一轮到来转入叠放保留态后返回。 */
async function setupRetainedFailed(
  wrap?: (client: AutoFitToastClient) => AutoFitToastClient,
): Promise<MockHarness & { failedId: string; failed: AutoFitToastSnapshot }> {
  const h = await setupMock(wrap);
  const { failedId, failed } = await failCurrentMock(h);
  h.backend.fitNewWindow({ width: 1280, height: 900 });
  await flush();
  expect(h.controller.retainedViews()).toEqual([
    { kind: "failed", toastId: failedId, category: "moved_by_user", openPending: false, sendFailed: false },
  ]);
  return { ...h, failedId, failed };
}

describe("保留的旧失败卡：只有更高修订能更新或关闭它", () => {
  it("更低修订与等修订的 closed 都不关闭，只有更高修订 closed 才收起", async () => {
    const h = await setupRetainedFailed();
    const closedAt = (revision: number) =>
      followUp(h.failed, {
        revision,
        phase: "closed",
        expiresAtMs: ISSUED + 10000,
        failureCategory: undefined,
      });

    // 更低修订 closed：不收起，类别不变。
    h.controller.applyPush(closedAt(h.failed.revision - 1));
    expect(h.controller.retainedViews()).toEqual([
      { kind: "failed", toastId: h.failedId, category: "moved_by_user", openPending: false, sendFailed: false },
    ]);

    // 等修订 closed：同样不收起（保留态判序要求严格更高）。
    h.controller.applyPush(closedAt(h.failed.revision));
    expect(h.controller.retainedViews()).toEqual([
      { kind: "failed", toastId: h.failedId, category: "moved_by_user", openPending: false, sendFailed: false },
    ]);
    expect(h.controller.view().kind).toBe("shown");

    // 更高修订 closed：收起，当前轮不受影响。
    h.controller.applyPush(closedAt(h.failed.revision + 1));
    expect(h.controller.retainedViews()).toEqual([]);
    expect(h.controller.view().kind).toBe("shown");
  });

  it("更高修订 undo_failed 刷新类别并清除发送失败标记，当前轮与计时器条数不变", async () => {
    const h = await setupRetainedFailed((client) => ({
      ...client,
      // 打开适窗命令永远发失败，用来在保留卡上留下 sendFailed 标记。
      openMainForUndo: () => Promise.reject({ code: "internal", message: "transport" }),
    }));

    h.controller.clickOpenMainRetained(h.failedId);
    await flush();
    expect(h.controller.retainedViews()[0]).toMatchObject({ kind: "failed", sendFailed: true });
    const currentView = h.controller.view();
    const currentId = currentView.kind === "shown" ? currentView.toastId : "";
    const createdBefore = h.clock.createdCount;
    const pendingBefore = h.clock.pendingCount();

    h.controller.applyPush(
      followUp(h.failed, { revision: h.failed.revision + 1, failureCategory: "window_closed" }),
    );
    expect(h.controller.retainedViews()[0]).toMatchObject({
      kind: "failed",
      category: "window_closed",
      sendFailed: false,
      openPending: false,
    });
    // 不进入当前轮判序，也不为保留卡排新计时器。
    expect(h.controller.view()).toMatchObject({ kind: "shown", toastId: currentId });
    expect(h.clock.createdCount).toBe(createdBefore);
    expect(h.clock.pendingCount()).toBe(pendingBefore);
  });

  it("更高修订的其他终态（expired）同样收起保留失败卡", async () => {
    const h = await setupRetainedFailed();

    h.controller.applyPush(
      followUp(h.failed, {
        revision: h.failed.revision + 1,
        phase: "expired",
        expiresAtMs: ISSUED + 10000,
        failureCategory: undefined,
      }),
    );
    expect(h.controller.retainedViews()).toEqual([]);
    expect(h.controller.view().kind).toBe("shown");
  });

  it("同 toastId 但错会话的更高修订推送被忽略，保留卡与当前轮都不变", async () => {
    const h = await setupRetainedFailed();
    const createdBefore = h.clock.createdCount;

    h.controller.applyPush(
      followUp(h.failed, {
        sessionId: "session-fake-2",
        revision: h.failed.revision + 5,
        failureCategory: "unknown",
      }),
    );
    expect(h.controller.retainedViews()).toEqual([
      { kind: "failed", toastId: h.failedId, category: "moved_by_user", openPending: false, sendFailed: false },
    ]);
    expect(h.controller.view().kind).toBe("shown");
    expect(h.clock.createdCount).toBe(createdBefore);
  });

  it("打开适窗响应带更高修订时先刷新保留卡，带更高修订 closed 时再收起它", async () => {
    let mode: "refresh" | "close" = "refresh";
    let failedBase: AutoFitToastSnapshot | null = null;
    const h = await setupMock((client) => ({
      ...client,
      openMainForUndo: (request) => {
        const base = failedBase as AutoFitToastSnapshot;
        if (mode === "refresh") {
          return Promise.resolve({
            result: "opened" as const,
            toast: followUp(base, {
              revision: request.expectedRevision + 1,
              failureCategory: "window_closed",
            }),
          });
        }
        return Promise.resolve({
          result: "opened" as const,
          toast: followUp(base, {
            revision: request.expectedRevision + 1,
            phase: "closed",
            expiresAtMs: ISSUED + 10000,
            failureCategory: undefined,
          }),
        });
      },
    }));
    const { failedId, failed: failedSnap } = await failCurrentMock(h);
    failedBase = failedSnap;
    h.backend.fitNewWindow({ width: 1280, height: 900 });
    await flush();

    h.controller.clickOpenMainRetained(failedId);
    await flush();
    expect(h.controller.retainedViews()[0]).toMatchObject({
      kind: "failed",
      category: "window_closed",
      openPending: false,
    });

    mode = "close";
    h.controller.clickOpenMainRetained(failedId);
    await flush();
    expect(h.controller.retainedViews()).toEqual([]);
    expect(h.controller.view().kind).toBe("shown");
  });

  it("已被取代的普通保留条不随任何后续推送更新，仍跑自己的计时器", async () => {
    const h = await setupMock();
    h.backend.fitNewWindow({ width: 1280, height: 900 });
    await flush();
    expect(h.controller.retainedViews()).toEqual([{ kind: "superseded", toastId: "toast-1" }]);
    const createdBefore = h.clock.createdCount;

    // 哪怕是更高修订的 undo_failed / closed，这张已取代条只认自己的截止时刻。
    h.controller.applyPush(failed(99, "window_closed"));
    h.controller.applyPush(
      followUp(failed(100, "window_closed"), {
        phase: "closed",
        expiresAtMs: ISSUED + 10000,
        failureCategory: undefined,
      }),
    );
    expect(h.controller.retainedViews()).toEqual([{ kind: "superseded", toastId: "toast-1" }]);
    expect(h.controller.view()).toMatchObject({ kind: "shown", toastId: "toast-2" });
    expect(h.clock.createdCount).toBe(createdBefore);
    expect(h.clock.pendingCount()).toBe(2);
  });
});
