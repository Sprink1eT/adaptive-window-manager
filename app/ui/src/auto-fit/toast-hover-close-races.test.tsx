// #214 提示卡悬停暂停、逐卡关闭与提示面租约：受控时钟 + 模拟后端。
// 当前卡的暂停由后端算（这里用模拟后端），旧卡被取代后由前端本地接着算，不发命令。
import { act, cleanup, render } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";

import type { AutoFitToastClient } from "../ipc/m3a-auto-fit-client";
import { MockAutoFitBackend, sampleToast } from "../ipc/m3a-auto-fit-mock";
import { ManualClock, flush } from "./test-clock";
import { AutoFitToastController } from "./toast-controller";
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

async function failCurrent(h: Harness): Promise<void> {
  h.backend.setNextUndoOutcome("window_closed");
  await step(() => h.controller.clickUndo());
  expect(h.controller.view().kind).toBe("failed");
}

describe("关闭生效晚于空面报告（#214 审查）", () => {
  type Held = { run: () => void };

  async function setupHeld(mode: "response" | "push-only") {
    const held: Held[] = [];
    const h = await setup((base) => ({
      ...base,
      dismissToast: (request) =>
        new Promise((resolve, reject) => {
          held.push({
            run: () => {
              const sent = base.dismissToast!(request);
              if (mode === "response") {
                sent.then(resolve, reject);
              }
            },
          });
        }),
    }));
    return { h, held };
  }

  function reports(h: Harness): number {
    return h.calls.filter((call) => call === "report_empty").length;
  }

  it("最后一张失败卡：先报空面得 still_active，关闭响应回来后补报一次并隐藏", async () => {
    const { h, held } = await setupHeld("response");
    await failCurrent(h);
    await step(() => h.controller.dismissCurrent());
    await step(() => h.controller.reportSurfaceEmpty());
    expect(reports(h)).toBe(1);
    expect(h.backend.surfaceHiddenCount).toBe(0);
    await step(() => held[0].run());
    expect(reports(h)).toBe(2);
    expect(h.backend.surfaceHiddenCount).toBe(1);
    await step(() => h.controller.reportSurfaceEmpty());
    expect(reports(h)).toBe(2);
  });

  it("关闭响应丢失、只收到推送：同样补报一次", async () => {
    const { h, held } = await setupHeld("push-only");
    await failCurrent(h);
    await step(() => h.controller.dismissCurrent());
    await step(() => h.controller.reportSurfaceEmpty());
    await step(() => held[0].run());
    expect(reports(h)).toBe(2);
    expect(h.backend.surfaceHiddenCount).toBe(1);
  });

  it("补报前新卡已到：不补报、不隐藏，新卡照常显示", async () => {
    const { h, held } = await setupHeld("response");
    await failCurrent(h);
    await step(() => h.controller.dismissCurrent());
    await step(() => h.controller.reportSurfaceEmpty());
    await step(() => h.backend.fitNewWindow(SIZE));
    await step(() => h.controller.surfaceVisible());
    await step(() => held[0].run());
    expect(reports(h)).toBe(1);
    expect(h.backend.surfaceHiddenCount).toBe(0);
    expect(h.controller.view()).toMatchObject({ kind: "shown", toastId: "toast-2" });
  });
});

describe("关闭生效与空面报告的隔离乱序（#214 返修审查）", () => {
  interface Isolated {
    h: Harness;
    runDismiss: () => void;
    releaseReport: () => void;
    sentReports: { lastToastSeq: number; lastRevision: number }[];
  }

  // 推送里过滤掉带 dismissed 的快照，只让关闭响应把关闭带回；空面报告立即交后端判定、响应可扣住。
  async function setupIsolated(holdReport: boolean): Promise<Isolated> {
    const heldDismiss: (() => void)[] = [];
    const heldReport: (() => void)[] = [];
    const sentReports: { lastToastSeq: number; lastRevision: number }[] = [];
    const h = await setup((base) => ({
      ...base,
      onToastChanged: (handler) =>
        base.onToastChanged((snapshot) => {
          if (snapshot.dismissed !== true) {
            handler(snapshot);
          }
        }),
      dismissToast: (request) =>
        new Promise((resolve, reject) => {
          heldDismiss.push(() => base.dismissToast!(request).then(resolve, reject));
        }),
      reportToastSurfaceEmpty: (request) => {
        sentReports.push({ lastToastSeq: request.lastToastSeq, lastRevision: request.lastRevision });
        const answer = base.reportToastSurfaceEmpty(request);
        if (!holdReport || heldReport.length > 0 || sentReports.length > 1) {
          return answer;
        }
        return new Promise((resolve, reject) => {
          heldReport.push(() => answer.then(resolve, reject));
        });
      },
    }));
    return {
      h,
      runDismiss: () => heldDismiss.shift()!(),
      releaseReport: () => heldReport.shift()!(),
      sentReports,
    };
  }

  it("① 只有关闭响应、没有推送：按最新水位补报一次并隐藏", async () => {
    const { h, runDismiss, sentReports } = await setupIsolated(false);
    await failCurrent(h);
    await step(() => h.controller.dismissCurrent());
    await step(() => h.controller.reportSurfaceEmpty());
    expect(h.backend.surfaceHiddenCount).toBe(0);
    await step(runDismiss);
    expect(sentReports).toEqual([
      { lastToastSeq: 1, lastRevision: 3 },
      { lastToastSeq: 1, lastRevision: 4 },
    ]);
    expect(h.backend.surfaceHiddenCount).toBe(1);
    await step(() => h.controller.reportSurfaceEmpty());
    expect(sentReports).toHaveLength(2);
  });

  it.each([false, true])("旧失败卡最后关闭后，同水位空面可隐藏（延迟报告响应 %s）", async (delayReport) => {
    const { h, runDismiss, releaseReport, sentReports } = await setupIsolated(delayReport);
    await failCurrent(h);
    await step(() => h.backend.fitNewWindow(SIZE));
    await advance(h.clock, 10000);
    await step(() => h.controller.dismissRetained("toast-1"));
    await step(() => h.controller.reportSurfaceEmpty());
    expect(sentReports).toEqual([{ lastToastSeq: 2, lastRevision: 2 }]);
    expect(h.backend.surfaceHiddenCount).toBe(0);
    await step(runDismiss);
    expect(h.backend.surfaceHiddenCount).toBe(1);
    if (delayReport) {
      await step(releaseReport);
    }
    expect(sentReports).toHaveLength(1);
    expect(h.backend.surfaceHiddenCount).toBe(1);
  });

  it("① 之后新卡先到：不补报、不隐藏", async () => {
    const { h, runDismiss, sentReports } = await setupIsolated(false);
    await failCurrent(h);
    await step(() => h.controller.dismissCurrent());
    await step(() => h.controller.reportSurfaceEmpty());
    await step(() => h.backend.fitNewWindow(SIZE));
    await step(() => h.controller.surfaceVisible());
    await step(runDismiss);
    expect(sentReports).toHaveLength(1);
    expect(h.backend.surfaceHiddenCount).toBe(0);
    expect(h.controller.view()).toMatchObject({ kind: "shown", toastId: "toast-2" });
  });

  it("② 关闭生效先到、旧空面请求的 still_active 后到：按最新水位补报一次并隐藏", async () => {
    const { h, runDismiss, releaseReport, sentReports } = await setupIsolated(true);
    await failCurrent(h);
    await step(() => h.controller.dismissCurrent());
    await step(() => h.controller.reportSurfaceEmpty()); // 后端此时判 still_active，响应被扣住
    await step(runDismiss); // 关闭响应先回来
    expect(sentReports).toHaveLength(1);
    await step(releaseReport); // 旧请求的 still_active 后到
    expect(sentReports).toEqual([
      { lastToastSeq: 1, lastRevision: 3 },
      { lastToastSeq: 1, lastRevision: 4 },
    ]);
    expect(h.backend.surfaceHiddenCount).toBe(1);
    await step(() => h.controller.reportSurfaceEmpty());
    expect(sentReports).toHaveLength(2);
  });

  it("② 之后新卡先到：still_active 后到也不补报、不隐藏", async () => {
    const { h, runDismiss, releaseReport, sentReports } = await setupIsolated(true);
    await failCurrent(h);
    await step(() => h.controller.dismissCurrent());
    await step(() => h.controller.reportSurfaceEmpty());
    await step(runDismiss);
    await step(() => h.backend.fitNewWindow(SIZE));
    await step(() => h.controller.surfaceVisible());
    await step(releaseReport);
    expect(sentReports).toHaveLength(1);
    expect(h.backend.surfaceHiddenCount).toBe(0);
    expect(h.controller.view()).toMatchObject({ kind: "shown", toastId: "toast-2" });
  });
});

it("悬停旧卡重绘时，当前卡既有动画仍沿原时间线走", async () => {
  const h = await setup();
  await step(() => h.backend.fitNewWindow(SIZE));
  const { container } = render(
    <ToastView controller={h.controller} exitMs={0} now={h.clock.now} setTimer={h.clock.setTimer} />,
  );
  const currentFill = () => container.querySelector<HTMLElement>('[role="status"] .toast-countdown__fill')!;
  const fill = currentFill();
  expect(fill.style.getPropertyValue("--toast-countdown-from")).toBe("1");
  expect(fill.style.getPropertyValue("--toast-countdown-ms")).toBe("10000ms");
  await advance(h.clock, 5000);
  await step(() => h.controller.pointerEnterRetained("toast-1"));
  expect(currentFill()).toBe(fill);
  expect(fill.style.getPropertyValue("--toast-countdown-from")).toBe("1");
  expect(fill.style.getPropertyValue("--toast-countdown-ms")).toBe("10000ms");
  expect(fill.style.getPropertyValue("--toast-countdown-current")).toBe("0.5");
});
