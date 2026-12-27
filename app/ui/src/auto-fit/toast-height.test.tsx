// #244 提示宿主高度报告的接线：宿主 + 控制器 + 模拟后端，外加测量函数。
// 只验证前端义务（量什么、何时报、带什么）；原生改窗、卡外命中与不抢焦点要在 Windows 真机复测。
import { act, cleanup, render } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";

import type { AutoFitToastClient } from "../ipc/m3a-auto-fit-client";
import { MockAutoFitBackend, sampleToast } from "../ipc/m3a-auto-fit-mock";
import type { AutoFitToastSnapshot } from "../ipc/m3a-auto-fit-shapes";
import { ManualClock, flush } from "./test-clock";
import { AutoFitToastController } from "./toast-controller";
import { measureToastStack } from "./toast-height-measure";
import { ToastHost } from "./ToastHost";

afterEach(cleanup);

const ISSUED = 1760000001000;
const EPOCH = "0123456789abcdef0123456789abcdef";
const CARD = 68;
const GAP = 4;

/** 测试里没有真实布局：按卡片数算高度，形状与真实测量一致（卡高之和加卡间距）。 */
function fakeMeasure(stack: HTMLElement): number | null {
  const count = stack.children.length;
  return count === 0 ? null : count * CARD + (count - 1) * GAP;
}

function immediateFrame(callback: () => void): () => void {
  let cancelled = false;
  queueMicrotask(() => {
    if (!cancelled) {
      callback();
    }
  });
  return () => {
    cancelled = true;
  };
}

async function mount(options: { epoch?: boolean; reportSurfaceHeight?: boolean } = {}) {
  const clock = new ManualClock(ISSUED + 1000);
  const backend = new MockAutoFitBackend({ nowMs: clock.now, schedule: clock.setTimer });
  if (options.epoch !== false) {
    backend.surfaceHeight.enable(EPOCH);
  }
  await act(async () => {
    render(
      <ToastHost
        client={backend.toastClient()}
        reportSurfaceEmpty
        reportSurfaceHeight={options.reportSurfaceHeight ?? true}
        requestFrame={immediateFrame}
        measureStack={fakeMeasure}
        forceReducedMotion
        now={clock.now}
        setTimer={clock.setTimer}
      />,
    );
    await flush();
  });
  await act(flush);
  return { clock, backend, reports: backend.surfaceHeight.reports };
}

describe("提示宿主高度报告（#244）", () => {
  it("单卡报 68，带受信会话、文档代次和当前水位", async () => {
    const { backend, reports } = await mount();
    expect(reports).toHaveLength(1);
    expect(reports[0]).toMatchObject({
      sessionId: "session-1",
      surfaceEpoch: EPOCH,
      lastToastSeq: 1,
      lastRevision: 1,
      contentHeight: CARD,
    });
    expect(backend.surfaceHeight.hostHeight).toBe(CARD);
  });

  it("新一轮叠成两张卡时按新水位报两卡高度，序号严格递增", async () => {
    const { backend, reports } = await mount();
    await act(async () => {
      backend.fitNewWindow({ width: 1280, height: 900 });
      await flush();
    });
    await act(flush);
    const last = reports[reports.length - 1];
    expect(last).toMatchObject({ lastToastSeq: 2, contentHeight: CARD * 2 + GAP });
    const seqs = reports.map((item) => item.layoutSeq);
    expect(seqs).toEqual([...seqs].sort((a, b) => a - b));
    expect(new Set(seqs).size).toBe(seqs.length);
    expect(backend.surfaceHeight.hostHeight).toBe(CARD * 2 + GAP);
  });

  it("旧后端（拉取无文档代次）不发高度", async () => {
    const { reports } = await mount({ epoch: false });
    expect(reports).toHaveLength(0);
  });

  it("宿主没打开高度报告时不发", async () => {
    const { reports } = await mount({ reportSurfaceHeight: false });
    expect(reports).toHaveLength(0);
  });
});

describe("控制器的高度基线", () => {
  function controlled(pulled: { toast: AutoFitToastSnapshot | null; surfaceEpoch?: string }) {
    let push: ((toast: AutoFitToastSnapshot) => void) | null = null;
    const base = new MockAutoFitBackend({ schedule: null }).toastClient();
    const client: AutoFitToastClient = {
      ...base,
      getToastState: () => Promise.resolve(pulled),
      onToastChanged: (handler) => {
        push = handler;
        return Promise.resolve(() => undefined);
      },
    };
    const controller = new AutoFitToastController({ client, onError: () => undefined });
    return { controller, push: (toast: AutoFitToastSnapshot) => push?.(toast) };
  }

  it("旧后端没有文档代次时基线为空", async () => {
    const { controller } = controlled({ toast: sampleToast() });
    await controller.start();
    expect(controller.heightBaseline()).toBeNull();
  });

  it("显示后与拉取同水位的定向快照也唤醒一次重测", async () => {
    const { controller, push } = controlled({ toast: sampleToast(), surfaceEpoch: EPOCH });
    let notified = 0;
    controller.onHeightBaseline(() => {
      notified += 1;
    });
    await controller.start();
    expect(controller.heightBaseline()).toEqual({
      surfaceEpoch: EPOCH,
      sessionId: "session-1",
      lastToastSeq: 1,
      lastRevision: 1,
      wake: 0,
    });
    const before = notified;
    push(sampleToast());
    expect(controller.heightBaseline()?.wake).toBe(1);
    expect(notified).toBeGreaterThan(before);
    controller.dispose();
  });
});

describe("高度专用重拉（stale_state 之后）", () => {
  const NEW_EPOCH = "fedcba9876543210fedcba9876543210";
  type Pulled = { toast: AutoFitToastSnapshot | null; surfaceEpoch?: string };

  function pulls(first: Pulled) {
    let push: ((toast: AutoFitToastSnapshot) => void) | null = null;
    const queued: Array<(value: Pulled) => void> = [];
    let calls = 0;
    const base = new MockAutoFitBackend({ schedule: null }).toastClient();
    const client: AutoFitToastClient = {
      ...base,
      getToastState: () => {
        calls += 1;
        if (calls === 1) {
          return Promise.resolve(first);
        }
        return new Promise<Pulled>((resolve) => queued.push(resolve));
      },
      onToastChanged: (handler) => {
        push = handler;
        return Promise.resolve(() => undefined);
      },
    };
    const clock = new ManualClock(ISSUED);
    const controller = new AutoFitToastController({ client, now: clock.now, setTimer: clock.setTimer });
    return { controller, queued, push: (toast: AutoFitToastSnapshot) => push?.(toast) };
  }

  const nextRound = (): AutoFitToastSnapshot => ({
    ...sampleToast(),
    toastId: "toast-2",
    toastSeq: 2,
    undoToken: "undo-token-toast-2",
  });

  it("旧卡与新会话首推同名时，错会话仍触发可信补拉，连续退役的会话都不能靠推送复活", async () => {
    const { controller, queued, push } = pulls({ toast: sampleToast(), surfaceEpoch: EPOCH });
    await controller.start();
    push(nextRound());
    expect(controller.retainedViews()[0].toastId).toBe("toast-1");
    const newer = { ...sampleToast(), sessionId: "session-2" };
    const sync = controller.repullForHeight();
    push(newer);
    queued[0]({ toast: null, surfaceEpoch: NEW_EPOCH });
    await flush();
    expect(queued).toHaveLength(2);
    queued[1]({ toast: newer, surfaceEpoch: NEW_EPOCH });
    await sync;
    expect(controller.heightBaseline()).toMatchObject({ sessionId: "session-2", lastToastSeq: 1 });
    expect(controller.retainedViews()).toHaveLength(0);
    const empty = controller.repullForHeight();
    queued[2]({ toast: null, surfaceEpoch: NEW_EPOCH });
    await empty;
    push(sampleToast());
    push(newer);
    expect(controller.heightBaseline()).toBeNull();
    controller.dispose();
  });

  it("当前轮也在保留栈时，重复推送唤醒重测，更高修订推进水位，低修订不回退", async () => {
    const { controller, push } = pulls({ toast: sampleToast(), surfaceEpoch: EPOCH });
    await controller.start();
    const superseded = { ...sampleToast(), phase: "superseded" as const, revision: 2 };
    push(superseded);
    push(superseded);
    expect(controller.heightBaseline()).toMatchObject({ lastRevision: 2, wake: 2 });
    push({ ...superseded, revision: 3 });
    push(superseded);
    expect(controller.heightBaseline()).toMatchObject({ lastRevision: 3, wake: 3 });
    expect(controller.retainedViews()).toHaveLength(1);
    controller.dispose();
  });

  it("无更新的可信 null：新文档代次下没有快照，不拿旧会话水位去报", async () => {
    const { controller, queued } = pulls({ toast: sampleToast(), surfaceEpoch: EPOCH });
    await controller.start();
    expect(controller.heightBaseline()).not.toBeNull();
    const repull = controller.repullForHeight();
    queued[0]({ toast: null, surfaceEpoch: NEW_EPOCH });
    await repull;
    expect(controller.heightBaseline()).toBeNull();
    controller.dispose();
  });

  const sessionB = (): AutoFitToastSnapshot => ({
    ...sampleToast(),
    sessionId: "session-2",
    toastId: "toast-b1",
    undoToken: "undo-token-toast-b1",
  });

  it("null 落定后，旧会话迟到的重复或新修订推送不重启高度报告", async () => {
    const { controller, queued, push } = pulls({ toast: sampleToast(), surfaceEpoch: EPOCH });
    await controller.start();
    const repull = controller.repullForHeight();
    queued[0]({ toast: null, surfaceEpoch: NEW_EPOCH });
    await repull;
    push(sampleToast());
    expect(controller.heightBaseline()).toBeNull();
    push({ ...sampleToast(), revision: 2 });
    expect(controller.heightBaseline()).toBeNull();
    expect(controller.retainedViews()).toHaveLength(0);
    controller.dispose();
  });

  it("null 落定后，新会话的首条推送恢复高度报告，代次与会话一起换", async () => {
    const { controller, queued, push } = pulls({ toast: sampleToast(), surfaceEpoch: EPOCH });
    await controller.start();
    const repull = controller.repullForHeight();
    queued[0]({ toast: null, surfaceEpoch: NEW_EPOCH });
    await repull;
    push(sessionB());
    expect(controller.heightBaseline()).toMatchObject({ surfaceEpoch: NEW_EPOCH, sessionId: "session-2" });
    controller.dispose();
  });

  it("新会话首条推送先于 null 到达被丢弃时，再做一次可信拉取接回它", async () => {
    const { controller, queued, push } = pulls({ toast: sampleToast(), surfaceEpoch: EPOCH });
    await controller.start();
    const repull = controller.repullForHeight();
    push(sessionB());
    queued[0]({ toast: null, surfaceEpoch: NEW_EPOCH });
    await flush();
    expect(controller.heightBaseline()).toBeNull();
    expect(queued).toHaveLength(2);
    queued[1]({ toast: sessionB(), surfaceEpoch: NEW_EPOCH });
    await repull;
    expect(controller.heightBaseline()).toMatchObject({ surfaceEpoch: NEW_EPOCH, sessionId: "session-2" });
    controller.dispose();
  });

  it("跨代：重拉期间先接纳旧会话更高修订，新代次的 null 仍退役它，旧推送不给新代次授权", async () => {
    const { controller, queued, push } = pulls({ toast: sampleToast(), surfaceEpoch: EPOCH });
    await controller.start();
    const repull = controller.repullForHeight();
    push({ ...sampleToast(), revision: 2 });
    queued[0]({ toast: null, surfaceEpoch: NEW_EPOCH });
    await repull;
    expect(controller.heightBaseline()).toBeNull();
    push({ ...sampleToast(), revision: 2 });
    push({ ...sampleToast(), revision: 3 });
    expect(controller.heightBaseline()).toBeNull();
    push(sessionB());
    expect(controller.heightBaseline()).toMatchObject({ surfaceEpoch: NEW_EPOCH, sessionId: "session-2" });
    controller.dispose();
  });

  it("同一代次下拉取期间已接受新推送，迟到的 null 不擦掉它", async () => {
    const { controller, queued, push } = pulls({ toast: sampleToast(), surfaceEpoch: EPOCH });
    await controller.start();
    const repull = controller.repullForHeight();
    push(nextRound());
    queued[0]({ toast: null, surfaceEpoch: EPOCH });
    await repull;
    expect(controller.heightBaseline()).toMatchObject({ surfaceEpoch: EPOCH, lastToastSeq: 2 });
    controller.dispose();
  });

  it("并发重拉只认最后发起的那次", async () => {
    const { controller, queued } = pulls({ toast: sampleToast(), surfaceEpoch: EPOCH });
    await controller.start();
    const older = controller.repullForHeight();
    const newer = controller.repullForHeight();
    queued[1]({ toast: nextRound(), surfaceEpoch: NEW_EPOCH });
    await newer;
    queued[0]({ toast: null, surfaceEpoch: EPOCH });
    await older;
    expect(controller.heightBaseline()).toMatchObject({ surfaceEpoch: NEW_EPOCH, lastToastSeq: 2 });
    controller.dispose();
  });
});

describe("卡片栈测量", () => {
  function stack(cards: string[], gap = "8px"): HTMLElement {
    const root = document.createElement("div");
    root.style.rowGap = gap;
    root.style.minHeight = "100vh";
    for (const style of cards) {
      const card = document.createElement("section");
      card.setAttribute("style", style);
      root.append(card);
    }
    document.body.append(root);
    return root;
  }

  it("量卡片边框盒之和加卡间距，向上取整，不量 100vh 容器", () => {
    const root = stack(["box-sizing: border-box; height: 68px", "box-sizing: border-box; height: 64.5px"]);
    expect(measureToastStack(root)).toBe(141);
  });

  it("内容盒的卡片补上内边距和边框", () => {
    const root = stack(["box-sizing: content-box; height: 40px; padding: 12px 0; border: 1px solid"]);
    expect(measureToastStack(root)).toBe(66);
  });

  it("没有卡片或样式算不出时不报", () => {
    expect(measureToastStack(stack([]))).toBeNull();
    expect(measureToastStack(stack(["display: block"]))).toBeNull();
  });
});
