// 撤销提示控制器测试（#171）：模拟后端 + 手动时钟，覆盖 77 号契约 M3a 的前端义务。
import { describe, expect, it } from "vitest";

import type { AutoFitToastClient } from "../ipc/m3a-auto-fit-client";
import { MockAutoFitBackend, sampleToast } from "../ipc/m3a-auto-fit-mock";
import type { AutoFitToastSnapshot } from "../ipc/m3a-auto-fit-shapes";
import { ManualClock, flush } from "./test-clock";
import { AutoFitToastController, type ToastView } from "./toast-controller";

const ISSUED = 1760000001000;

interface Harness {
  clock: ManualClock;
  backend: MockAutoFitBackend;
  controller: AutoFitToastController;
  calls: string[];
}

function spyClient(client: AutoFitToastClient, calls: string[]): AutoFitToastClient {
  return {
    getToastState: () => (calls.push("get"), client.getToastState()),
    undoToast: (request) => (calls.push("undo"), client.undoToast(request)),
    setToastHold: (request) => (calls.push(`hold:${request.action}`), client.setToastHold(request)),
    openMainForUndo: (request) => (calls.push("open_main"), client.openMainForUndo(request)),
    reportToastSurfaceEmpty: (request) => (calls.push("report_empty"), client.reportToastSurfaceEmpty(request)),
    onToastChanged: (handler) => client.onToastChanged(handler),
  };
}

async function setup(options: { initialToast?: AutoFitToastSnapshot | null; fadeMs?: number } = {}): Promise<Harness> {
  const clock = new ManualClock(ISSUED + 1000);
  const backend = new MockAutoFitBackend({
    nowMs: clock.now,
    schedule: clock.setTimer,
    initialToast: options.initialToast,
  });
  const calls: string[] = [];
  const controller = new AutoFitToastController({
    client: spyClient(backend.toastClient(), calls),
    now: clock.now,
    setTimer: clock.setTimer,
    undoneHoldMs: 1000,
    fadeMs: options.fadeMs ?? 200,
    onError: () => undefined,
  });
  await controller.start();
  await flush();
  return { clock, backend, controller, calls };
}

function kind(view: ToastView): string {
  return view.kind;
}

describe("撤销提示控制器", () => {
  it("启动后拉取样例提示，显示尺寸读数", async () => {
    const { controller } = await setup();
    expect(controller.view()).toEqual({
      kind: "shown",
      toastId: "toast-1",
      fittedSize: { width: 820, height: 640 },
      undoPending: false,
      sendFailed: false,
    });
  });

  it("没有 fittedSize 时视图尺寸为 null（界面只写“已适配”）", async () => {
    const { backend, controller } = await setup({ initialToast: null });
    backend.fitNewWindow();
    await flush();
    expect(controller.view()).toMatchObject({ kind: "shown", fittedSize: null });
  });

  it("到截止时刻本地隐藏；后端定时同步推进为 expired", async () => {
    const { clock, controller } = await setup();
    clock.advance(8999);
    expect(kind(controller.view())).toBe("shown");
    clock.advance(1);
    expect(kind(controller.view())).toBe("hidden");
  });

  it("悬停暂停倒计时，30 秒内离开从冻结的剩余接着倒数（#214）", async () => {
    const { clock, backend, controller, calls } = await setup();
    controller.pointerEnter(); // 距签发 1 秒，剩 9 秒
    await flush();
    expect(calls).toContain("hold:hold");
    const held = (await backend.toastClient().getToastState()).toast;
    expect(held).toMatchObject({
      held: true,
      expiresAtMs: ISSUED + 40000,
      hold: { startedAtMs: ISSUED + 1000, resumeAtMs: ISSUED + 31000, remainingMs: 9000 },
    });

    // 原 10 秒截止过了也不隐藏：旧定时器绑定的是旧修订。
    clock.advance(20000);
    expect(kind(controller.view())).toBe("shown");

    controller.pointerLeave();
    await flush();
    expect(calls).toContain("hold:release");
    const released = (await backend.toastClient().getToastState()).toast;
    expect(released).toMatchObject({ held: false, expiresAtMs: clock.nowMs + 9000 });
    expect(released?.hold).toBeUndefined();
    clock.advance(8999);
    expect(kind(controller.view())).toBe("shown");
    clock.advance(1);
    expect(kind(controller.view())).toBe("hidden");
  });

  it("暂停满 30 秒后自动接着倒数，之后离开不再加时（#214）", async () => {
    const { clock, backend, controller } = await setup();
    controller.pointerEnter();
    await flush();
    clock.advance(31000); // 暂停已满，已经倒数 1 秒
    controller.pointerLeave();
    await flush();
    const toast = (await backend.toastClient().getToastState()).toast;
    expect(toast?.expiresAtMs).toBe(ISSUED + 40000);
    clock.advance(7999);
    expect(kind(controller.view())).toBe("shown");
    clock.advance(1);
    expect(kind(controller.view())).toBe("hidden");
  });

  it("一直悬停：暂停满 30 秒后照样倒数到 0 消失（#214）", async () => {
    const { clock, controller } = await setup();
    controller.pointerEnter();
    await flush();
    clock.advance(38999);
    expect(kind(controller.view())).toBe("shown");
    clock.advance(1);
    expect(kind(controller.view())).toBe("hidden");
  });

  it("撤销成功：显示“已撤销”，1 秒后淡出再消失", async () => {
    const { clock, controller } = await setup();
    const seen: string[] = [];
    controller.subscribe((view) => seen.push(view.kind));
    controller.clickUndo();
    expect(controller.view()).toMatchObject({ kind: "shown", undoPending: true });
    await flush();
    expect(controller.view()).toEqual({ kind: "undone", toastId: "toast-1", leaving: false });
    // 推送 consumed 先于响应到达时不得闪隐。
    expect(seen).not.toContain("hidden");
    clock.advance(1000);
    expect(controller.view()).toEqual({ kind: "undone", toastId: "toast-1", leaving: true });
    clock.advance(200);
    expect(kind(controller.view())).toBe("hidden");
  });

  it("减少动画时“已撤销”停留 1 秒后直接消失", async () => {
    const { clock, controller } = await setup({ fadeMs: 0 });
    controller.clickUndo();
    await flush();
    clock.advance(1000);
    expect(kind(controller.view())).toBe("hidden");
  });

  it("撤销在途时不重发", async () => {
    const { controller, calls } = await setup();
    controller.clickUndo();
    controller.clickUndo();
    await flush();
    expect(calls.filter((call) => call === "undo")).toHaveLength(1);
  });

  it.each([
    ["window_closed"],
    ["blocked_by_system"],
    ["moved_by_user"],
    ["unknown"],
  ] as const)("撤销失败（%s）：显示对应失败，点“打开适窗”只发一次 open_main", async (category) => {
    const { clock, backend, controller, calls } = await setup();
    let opened = 0;
    backend.onOpenMain(() => {
      opened += 1;
    });
    backend.setNextUndoOutcome(category);
    controller.clickUndo();
    await flush();
    expect(controller.view()).toEqual({
      kind: "failed",
      toastId: "toast-1",
      category,
      openPending: false,
      sendFailed: false,
    });
    // 失败提示没有截止，过很久也不自动消失。
    clock.advance(120000);
    expect(kind(controller.view())).toBe("failed");
    controller.clickOpenMain();
    controller.clickOpenMain();
    await flush();
    expect(calls.filter((call) => call === "open_main")).toHaveLength(1);
    expect(opened).toBe(1);
    expect(kind(controller.view())).toBe("failed");
  });

  it("主窗重试成功：提示关闭；重试再失败：提示保留并刷新类别", async () => {
    const { backend, controller } = await setup();
    const undo = backend.undoActions();
    backend.setNextUndoOutcome("moved_by_user");
    controller.clickUndo();
    await flush();
    backend.setNextUndoOutcome("blocked_by_system");
    await undo.retryUndo();
    await flush();
    expect(controller.view()).toMatchObject({ kind: "failed", category: "blocked_by_system" });
    backend.setNextUndoOutcome("success");
    await undo.retryUndo();
    await flush();
    expect(kind(controller.view())).toBe("hidden");
  });

  it("主窗放弃：提示关闭", async () => {
    const { backend, controller } = await setup();
    backend.setNextUndoOutcome("unknown");
    controller.clickUndo();
    await flush();
    await backend.undoActions().abandonUndo();
    await flush();
    expect(kind(controller.view())).toBe("hidden");
  });

  it("新一轮取代旧轮；旧轮迟到的响应不隐藏新提示", async () => {
    const { backend, controller } = await setup();
    controller.clickUndo(); // 针对 toast-1，响应尚未回来
    backend.fitNewWindow({ width: 1280, height: 900 }); // toast-2 推送先到
    await flush();
    expect(controller.view()).toMatchObject({
      kind: "shown",
      toastId: "toast-2",
      fittedSize: { width: 1280, height: 900 },
    });
  });

  it("旧轮的本地定时器不隐藏新一轮", async () => {
    const { clock, backend, controller } = await setup();
    clock.advance(5000);
    backend.fitNewWindow({ width: 1024, height: 768 });
    await flush();
    clock.advance(4000); // toast-1 原截止已过
    expect(controller.view()).toMatchObject({ kind: "shown", toastId: "toast-2" });
  });

  it("已到截止的提示点撤销不发命令", async () => {
    const { clock, controller, calls } = await setup();
    clock.advance(9000);
    controller.clickUndo();
    await flush();
    expect(calls).not.toContain("undo");
  });

  it("开关关闭或暂停时不出提示", async () => {
    const { backend, controller } = await setup({ initialToast: null });
    backend.setSwitchEnabled(false);
    expect(backend.fitNewWindow({ width: 800, height: 600 })).toBeNull();
    backend.setSwitchEnabled(true);
    backend.setPaused(true);
    expect(backend.fitNewWindow({ width: 800, height: 600 })).toBeNull();
    await flush();
    expect(kind(controller.view())).toBe("hidden");
  });

  it("乱序推送：旧修订与旧轮次被忽略，重复推送无副作用", async () => {
    const { controller } = await setup();
    const base = sampleToast();
    controller.applyPush({ ...base, toastId: "toast-3", toastSeq: 3, undoToken: "t3", revision: 2, held: true });
    controller.applyPush({ ...base, toastId: "toast-3", toastSeq: 3, undoToken: "t3", revision: 1 });
    expect(controller.view()).toMatchObject({ kind: "shown", toastId: "toast-3" });
    controller.applyPush(base); // 更早一轮
    expect(controller.view()).toMatchObject({ toastId: "toast-3" });
  });

  it("响应 toast 为 null 只清它针对的那一轮", async () => {
    const calls: string[] = [];
    const clock = new ManualClock(ISSUED + 1000);
    let pushNewer: ((toast: AutoFitToastSnapshot) => void) | null = null;
    const client: AutoFitToastClient = {
      getToastState: () => Promise.resolve({ toast: sampleToast() }),
      undoToast: () => {
        calls.push("undo");
        pushNewer?.({ ...sampleToast(), toastId: "toast-2", toastSeq: 2, undoToken: "t2" });
        return Promise.resolve({ result: "stale_state", toast: null });
      },
      setToastHold: () => Promise.reject(new Error("unused")),
      openMainForUndo: () => Promise.reject(new Error("unused")),
      reportToastSurfaceEmpty: () => Promise.reject(new Error("unused")),
      onToastChanged: (handler) => {
        pushNewer = handler;
        return Promise.resolve(() => undefined);
      },
    };
    const controller = new AutoFitToastController({ client, now: clock.now, setTimer: clock.setTimer });
    await controller.start();
    await flush();
    controller.clickUndo();
    await flush();
    expect(calls).toEqual(["undo"]);
    expect(controller.view()).toMatchObject({ kind: "shown", toastId: "toast-2" });
  });

  it("拉取期间推送已推进时，拉回的 null 不擦掉推送结果", async () => {
    let resolvePull: ((value: { toast: AutoFitToastSnapshot | null }) => void) | null = null;
    let push: ((toast: AutoFitToastSnapshot) => void) | null = null;
    const client: AutoFitToastClient = {
      getToastState: () =>
        new Promise((resolve) => {
          resolvePull = resolve;
        }),
      undoToast: () => Promise.reject(new Error("unused")),
      setToastHold: () => Promise.reject(new Error("unused")),
      openMainForUndo: () => Promise.reject(new Error("unused")),
      reportToastSurfaceEmpty: () => Promise.reject(new Error("unused")),
      onToastChanged: (handler) => {
        push = handler;
        return Promise.resolve(() => undefined);
      },
    };
    const clock = new ManualClock(ISSUED + 1000);
    const controller = new AutoFitToastController({ client, now: clock.now, setTimer: clock.setTimer });
    const started = controller.start();
    await flush();
    push!(sampleToast());
    resolvePull!({ toast: null });
    await started;
    expect(controller.view()).toMatchObject({ kind: "shown", toastId: "toast-1" });
  });

  it("从不请求聚焦：控制器只调用提示的 4 条命令", async () => {
    const { controller, calls } = await setup();
    controller.pointerEnter();
    controller.pointerLeave();
    controller.clickUndo();
    await flush();
    expect(new Set(calls)).toEqual(new Set(["get", "hold:hold", "hold:release", "undo"]));
  });
});
