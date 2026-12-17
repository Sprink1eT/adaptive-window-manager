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
  SetAutoFitToastHoldResponse,
} from "../ipc/m3a-auto-fit-shapes";
import { flush } from "./test-clock";
import { AutoFitToastController } from "./toast-controller";

/** 样例提示 toast-1 在 ISSUED 签发，10 秒后到期（ISSUED + 10000），硬上限 60 秒。 */
const ISSUED = 1760000001000;

/** 合成尺寸，与样例的 820 × 640 明显不同，用来识别快照是否被覆盖。 */
const ALT_SIZE = { width: 111, height: 222 };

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
function shown(revision: number, expiresAtMs: number): AutoFitToastSnapshot {
  return {
    ...sampleToast(),
    revision,
    phase: "shown",
    held: false,
    expiresAtMs,
    fittedSize: { ...ALT_SIZE },
  };
}

/** 合成 undo_failed 快照：指定修订与失败类别（无截止时刻）。 */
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

interface ScriptedHarness {
  clock: CountingClock;
  controller: AutoFitToastController;
}

async function setupScripted(
  initial: AutoFitToastSnapshot = sampleToast(),
  setToastHold?: AutoFitToastClient["setToastHold"],
): Promise<ScriptedHarness> {
  const clock = new CountingClock(ISSUED + 1000);
  const unused = () => Promise.reject(new Error("unused"));
  const client: AutoFitToastClient = {
    getToastState: () => Promise.resolve({ toast: structuredClone(initial) }),
    onToastChanged: () => Promise.resolve(() => undefined),
    undoToast: unused,
    setToastHold: setToastHold ?? unused,
    openMainForUndo: unused,
    reportToastSurfaceEmpty: unused,
  };
  const controller = new AutoFitToastController({
    client,
    now: clock.now,
    setTimer: clock.setTimer,
    undoneHoldMs: 1000,
    fadeMs: 0,
    onError: () => undefined,
  });
  await controller.start();
  await flush();
  return { clock, controller };
}

/** 当前轮直接变成失败卡（修订 2）：推送一版 undo_failed，基线随之前进。 */
async function setupCurrentFailed(category: AutoFitFailureCategory = "moved_by_user"): Promise<ScriptedHarness> {
  const h = await setupScripted();
  h.controller.applyPush(failed(2, category));
  expect(h.controller.view()).toMatchObject({ kind: "failed", category });
  return h;
}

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

describe("dispose 清理：待执行计时器归零、过期回调零触发", () => {
  it("当前轮到期计时器：dispose 后取消该条，越过截止时刻也不触发", async () => {
    const h = await setupMock();
    expect(h.clock.pendingCount()).toBe(1);
    const expiryTimer = h.clock.entries()[0];
    expect(expiryTimer.at).toBe(ISSUED + 10000);

    let notified = 0;
    h.controller.subscribe(() => {
      notified += 1;
    });
    h.controller.dispose();
    expect(h.clock.pendingCount()).toBe(0);
    expect(expiryTimer.cancelCalls).toBeGreaterThanOrEqual(1);

    h.clock.advance(30000);
    // 关键区别于 toast-stack 的既有断言：不只“没通知”，回调本身一次都不跑。
    expect(h.clock.firedCount).toBe(0);
    expect(expiryTimer.firedCount).toBe(0);
    expect(notified).toBe(0);

    // 重复 dispose 不复活、不抛错，待执行仍为零。
    h.controller.dispose();
    expect(h.clock.pendingCount()).toBe(0);
  });

  it("保留的 superseded 计时器与当前轮计时器：dispose 一并取消", async () => {
    const h = await setupMock();
    h.backend.fitNewWindow({ width: 1280, height: 900 });
    await flush();
    // 旧条保留计时器（原截止）+ 新轮到期计时器，共两条待执行。
    expect(h.clock.pendingCount()).toBe(2);
    const pendingBefore = h.clock.entries().filter((entry) => !entry.cancelled);

    h.controller.dispose();
    expect(h.clock.pendingCount()).toBe(0);
    for (const entry of pendingBefore) {
      expect(entry.cancelCalls).toBeGreaterThanOrEqual(1);
    }

    h.clock.advance(60000);
    expect(h.clock.firedCount).toBe(0);
  });

  it("“已撤销”停留计时器：dispose 后取消，停留回调不再触发", async () => {
    const h = await setupMock(undefined, 200);
    h.controller.clickUndo();
    await flush();
    expect(h.controller.view()).toEqual({ kind: "undone", toastId: "toast-1", leaving: false });
    expect(h.clock.pendingCount()).toBe(1);

    h.controller.dispose();
    expect(h.clock.pendingCount()).toBe(0);
    h.clock.advance(60000);
    expect(h.clock.firedCount).toBe(0);
    expect(h.controller.view()).toEqual({ kind: "undone", toastId: "toast-1", leaving: false });
  });

  it("淡出阶段计时器：停留回调已触发一次，dispose 后淡出回调不再触发", async () => {
    const h = await setupMock(undefined, 200);
    h.controller.clickUndo();
    await flush();
    h.clock.advance(1000); // 停留结束，转入淡出，排下淡出计时器
    expect(h.controller.view()).toEqual({ kind: "undone", toastId: "toast-1", leaving: true });
    expect(h.clock.firedCount).toBe(1);
    expect(h.clock.pendingCount()).toBe(1);

    h.controller.dispose();
    expect(h.clock.pendingCount()).toBe(0);
    h.clock.advance(60000);
    expect(h.clock.firedCount).toBe(1); // 只剩停留那一次，淡出回调被取消
  });

  it("首次同步重试计时器：dispose 后取消，重试不再发出拉取", async () => {
    const clock = new CountingClock(ISSUED + 1000);
    let pulls = 0;
    const unused = () => Promise.reject(new Error("unused"));
    const client: AutoFitToastClient = {
      getToastState: () => {
        pulls += 1;
        return Promise.reject(new Error("transport"));
      },
      onToastChanged: () => Promise.resolve(() => undefined),
      undoToast: unused,
      setToastHold: unused,
      openMainForUndo: unused,
      reportToastSurfaceEmpty: unused,
    };
    const controller = new AutoFitToastController({
      client,
      now: clock.now,
      setTimer: clock.setTimer,
      onError: () => undefined,
    });
    await controller.start();
    await flush();
    expect(pulls).toBe(1);
    expect(clock.pendingCount()).toBe(1); // 等待第一次重试的计时器

    controller.dispose();
    expect(clock.pendingCount()).toBe(0);
    clock.advance(60000);
    expect(pulls).toBe(1);
    expect(clock.firedCount).toBe(0);
  });
});

describe("淘汰清理：挤出最旧条时取消其计时器", () => {
  it("第三条到达：被挤掉条的计时器已取消，越过其原截止时刻零触发，其余两条照常", async () => {
    const h = await setupMock();
    h.clock.advance(3000); // ISSUED + 4000
    h.backend.fitNewWindow({ width: 1280, height: 900 }); // toast-2，旧条 toast-1 保留
    await flush();
    expect(h.controller.retainedViews().map((view) => view.toastId)).toEqual(["toast-1"]);
    // 旧条原截止（+10000）的保留计时器排在最前，此后应被淘汰取消。
    const evictedTimer = h.clock.entries().filter((entry) => entry.at === ISSUED + 10000 && !entry.cancelled)[0];
    expect(evictedTimer).toBeDefined();

    h.clock.advance(1000); // ISSUED + 5000
    h.backend.fitNewWindow({ width: 900, height: 700 }); // toast-3 到达，挤掉 toast-1
    await flush();
    expect(h.controller.retainedViews().map((view) => `${view.kind}:${view.toastId}`)).toEqual([
      "superseded:toast-2",
    ]);
    // 待执行只剩 toast-2 的保留计时器与 toast-3 的到期计时器。
    expect(h.clock.pendingCount()).toBe(2);
    expect(evictedTimer.cancelled).toBe(true);
    expect(evictedTimer.cancelCalls).toBeGreaterThanOrEqual(1);
    expect(evictedTimer.firedCount).toBe(0);

    h.clock.advance(5000); // 越过被挤掉条的原截止时刻 +10000
    expect(h.clock.firedCount).toBe(0); // 若淘汰未取消，其回调会在这里触发
    expect(h.clock.pendingCount()).toBe(2);
    expect(h.controller.view()).toMatchObject({ kind: "shown", toastId: "toast-3" });

    h.clock.advance(4000); // +14000：toast-2 保留条自然到期，只触发它自己
    expect(h.clock.firedCount).toBe(1);
    expect(h.controller.retainedViews()).toEqual([]);
    expect(h.controller.view()).toMatchObject({ kind: "shown", toastId: "toast-3" });

    h.clock.advance(1000); // +15000：toast-3 到期
    expect(h.clock.pendingCount()).toBe(0);
    expect(h.controller.view().kind).toBe("hidden");
    expect(evictedTimer.firedCount).toBe(0);
  });

  it("失败保留态不被挤掉：被挤掉的是普通保留条，其计时器取消且过原截止零触发", async () => {
    const h = await setupMock();
    const { failedId } = await failCurrentMock(h);
    h.backend.fitNewWindow({ width: 1280, height: 900 }); // toast-2 当前轮，toast-1 转失败保留
    await flush();
    h.clock.advance(1000); // ISSUED + 2000
    h.backend.fitNewWindow({ width: 900, height: 700 }); // toast-3 到达：挤掉 toast-2 的保留条
    await flush();

    expect(h.controller.retainedViews()).toEqual([
      { kind: "failed", toastId: failedId, category: "moved_by_user", openPending: false, sendFailed: false },
    ]);
    // toast-2 原截止 +11000 排过两条（其当前轮计时器与保留计时器），都不得残留待执行。
    expect(h.clock.pendingCount()).toBe(1); // 只剩 toast-3 的到期计时器
    expect(h.clock.entriesAt(ISSUED + 11000).every((entry) => entry.cancelled)).toBe(true);

    h.clock.advance(9000); // 越过 toast-2 原截止
    expect(h.clock.firedCount).toBe(0);
    expect(h.controller.view()).toMatchObject({ kind: "shown", toastId: "toast-3" });

    h.clock.advance(1000); // toast-3 到期（+12000）
    expect(h.controller.view().kind).toBe("hidden");
    // 失败保留态没有截止，仍留着。
    expect(h.controller.retainedViews().map((view) => view.toastId)).toEqual([failedId]);
  });
});

describe("等修订与更低修订：推送路径两者都丢弃（内容与计时器都不变）", () => {
  it("推送等修订：不同尺寸/截止的同修订快照被忽略，仍按原截止隐藏、不重排计时器", async () => {
    const h = await setupScripted();
    const createdBefore = h.clock.createdCount;
    const pendingBefore = h.clock.entries().filter((entry) => !entry.cancelled && entry.firedCount === 0);

    // 同一轮（toast-1）、同修订 1，但尺寸与截止完全不同，理应被判重复而丢弃。
    h.controller.applyPush(shown(1, ISSUED + 60000));
    expect(h.controller.inspect().toast).toMatchObject({
      revision: 1,
      expiresAtMs: ISSUED + 10000,
      fittedSize: { width: 820, height: 640 },
    });
    expect(h.controller.view()).toMatchObject({ kind: "shown", fittedSize: { width: 820, height: 640 } });
    // 没有新建计时器，原待执行条目原样保留。
    expect(h.clock.createdCount).toBe(createdBefore);
    expect(h.clock.entries().filter((entry) => !entry.cancelled && entry.firedCount === 0)).toEqual(pendingBefore);

    h.clock.advance(9000); // 到原截止 +10000
    expect(h.controller.view().kind).toBe("hidden");
    expect(h.clock.firedCount).toBe(1);
  });

  it("推送更低修订：修订 3 基线后修订 2 被忽略，仍按修订 3 的截止隐藏", async () => {
    const h = await setupScripted();
    h.controller.applyPush(shown(3, ISSUED + 30000));
    expect(h.controller.inspect().toast).toMatchObject({ revision: 3, expiresAtMs: ISSUED + 30000 });
    const createdBefore = h.clock.createdCount;

    h.controller.applyPush(shown(2, ISSUED + 2000));
    expect(h.controller.inspect().toast).toMatchObject({
      revision: 3,
      expiresAtMs: ISSUED + 30000,
      fittedSize: ALT_SIZE,
    });
    expect(h.clock.createdCount).toBe(createdBefore);
    expect(h.clock.pendingCount()).toBe(1);

    h.clock.advance(1000); // 越过低修订声称的截止 +2000，仍显示
    expect(h.controller.view()).toMatchObject({ kind: "shown" });
    h.clock.advance(28000); // 到修订 3 的截止 +30000
    expect(h.controller.view().kind).toBe("hidden");
  });

  it("命令响应等修订：悬停回执带同修订的不同内容时不覆盖基线，并按当前状态补发", async () => {
    const holds: string[] = [];
    const deliveries: ((response: SetAutoFitToastHoldResponse) => void)[] = [];
    const h = await setupScripted(sampleToast(), (request) => {
      holds.push(request.action);
      return new Promise<SetAutoFitToastHoldResponse>((resolve) => {
        deliveries.push(resolve);
      });
    });
    const createdBefore = h.clock.createdCount;

    h.controller.pointerEnter();
    expect(holds).toEqual(["hold"]);
    // 回执修订与基线修订相同（1），但声称已保活、截止延到 60 秒、尺寸不同。
    deliveries.shift()!({
      result: "held",
      toast: { ...shown(1, ISSUED + 60000), held: true },
    });
    await flush();

    // 响应路径只接受更高修订：基线纹丝不动，计时器不重排。
    expect(h.controller.inspect().toast).toMatchObject({
      revision: 1,
      held: false,
      expiresAtMs: ISSUED + 10000,
      fittedSize: { width: 820, height: 640 },
    });
    expect(h.clock.createdCount).toBe(createdBefore);
    // 指针仍在卡片上而基线未保活，按最新状态再发一次 hold（与更低修订回执同一规则）。
    expect(holds).toEqual(["hold", "hold"]);
    expect(deliveries).toHaveLength(1);
  });
});

describe("等修订与更低修订：拉取路径等修订被接纳、更低修订被丢弃（与推送不同）", () => {
  it("拉取等修订：覆盖快照并重排计时器，越过原截止仍显示、新截止才隐藏", async () => {
    const h = await setupScripted();
    const createdBefore = h.clock.createdCount;

    h.controller.applyPull(shown(1, ISSUED + 60000));
    expect(h.controller.inspect().toast).toMatchObject({
      revision: 1,
      expiresAtMs: ISSUED + 60000,
      fittedSize: ALT_SIZE,
    });
    // 接纳即在 accept 里重排：多建一条，原条被取消，待执行仍为一条。
    expect(h.clock.createdCount).toBe(createdBefore + 1);
    expect(h.clock.pendingCount()).toBe(1);
    expect(h.clock.entriesAt(ISSUED + 10000).every((entry) => entry.cancelled)).toBe(true);

    h.clock.advance(9000); // 越过原截止 +10000
    expect(h.controller.view()).toMatchObject({ kind: "shown" });
    expect(h.clock.firedCount).toBe(0);
    h.clock.advance(50000); // 到新截止 +60000
    expect(h.controller.view().kind).toBe("hidden");
    expect(h.clock.firedCount).toBe(1);
  });

  it("拉取更低修订：修订 3 基线后拉回修订 2 被忽略，不覆盖、不重排", async () => {
    const h = await setupScripted();
    h.controller.applyPush(shown(3, ISSUED + 30000));
    const createdBefore = h.clock.createdCount;

    h.controller.applyPull(shown(2, ISSUED + 60000));
    expect(h.controller.inspect().toast).toMatchObject({ revision: 3, expiresAtMs: ISSUED + 30000 });
    expect(h.clock.createdCount).toBe(createdBefore);
    expect(h.clock.pendingCount()).toBe(1);

    h.clock.advance(29000); // 到修订 3 的截止
    expect(h.controller.view().kind).toBe("hidden");
  });
});

describe("当前轮失败卡：等/低修订不刷新类别，更高修订刷新并可关闭", () => {
  it("推送等修订的 undo_failed：类别不刷新（与拉取等修订相对）", async () => {
    const h = await setupCurrentFailed("moved_by_user");
    expect(h.clock.pendingCount()).toBe(0); // 失败卡没有截止计时器

    h.controller.applyPush(failed(2, "window_closed"));
    expect(h.controller.view()).toMatchObject({ kind: "failed", category: "moved_by_user" });
    expect(h.controller.inspect().toast).toMatchObject({ revision: 2, failureCategory: "moved_by_user" });
    expect(h.clock.pendingCount()).toBe(0);
  });

  it("推送更低修订的 undo_failed：类别不刷新", async () => {
    const h = await setupScripted();
    h.controller.applyPush(failed(2, "moved_by_user"));
    h.controller.applyPush(failed(3, "blocked_by_system"));
    expect(h.controller.view()).toMatchObject({ kind: "failed", category: "blocked_by_system" });
    const createdBefore = h.clock.createdCount;

    h.controller.applyPush(failed(2, "window_closed"));
    h.controller.applyPush(failed(1, "unknown"));
    expect(h.controller.view()).toMatchObject({ kind: "failed", category: "blocked_by_system" });
    expect(h.controller.inspect().toast).toMatchObject({ revision: 3 });
    expect(h.clock.createdCount).toBe(createdBefore);
  });

  it("推送更高修订先刷新失败类别，再以更高修订 closed 关闭当前失败卡", async () => {
    const h = await setupCurrentFailed("moved_by_user");

    h.controller.applyPush(failed(3, "window_closed"));
    expect(h.controller.view()).toMatchObject({ kind: "failed", category: "window_closed" });

    h.controller.applyPush(
      followUp(failed(3, "window_closed"), {
        revision: 4,
        phase: "closed",
        expiresAtMs: ISSUED + 10000,
        failureCategory: undefined,
      }),
    );
    expect(h.controller.view().kind).toBe("hidden");
    expect(h.controller.inspect().toast).toMatchObject({ phase: "closed", revision: 4 });
    expect(h.clock.pendingCount()).toBe(0);
  });

  it("拉取等修订的 undo_failed：类别被刷新（拉取路径接纳同修订，与推送不同）", async () => {
    const h = await setupCurrentFailed("moved_by_user");

    h.controller.applyPull(failed(2, "window_closed"));
    expect(h.controller.view()).toMatchObject({ kind: "failed", category: "window_closed" });
    expect(h.controller.inspect().toast).toMatchObject({ revision: 2, failureCategory: "window_closed" });
  });
});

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
