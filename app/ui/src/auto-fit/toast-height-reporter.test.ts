// #244 前端收敛规则：同帧合并、序号单调、去重与重报、旧响应丢弃、
// limited/inactive 不循环、stale_state 至多重新拉取一次、出错停用或不重试。
import { describe, expect, it } from "vitest";

import type { IpcError } from "../ipc/types";
import type {
  ReportToastSurfaceHeightRequest,
  ReportToastSurfaceHeightResponse,
  ReportToastSurfaceHeightResult,
} from "../ipc/m3a-toast-height-shapes";
import { flush } from "./test-clock";
import {
  ToastHeightReporter,
  type ToastHeightBaseline,
  type ToastHeightDocumentState,
} from "./toast-height-reporter";

interface Pending {
  request: ReportToastSurfaceHeightRequest;
  resolve: (response: ReportToastSurfaceHeightResponse) => void;
  reject: (error: IpcError) => void;
}

function harness(
  initial: ToastHeightBaseline | null = baseline(),
  documentState: ToastHeightDocumentState = { disabled: false },
) {
  const state = {
    baseline: initial,
    frames: [] as Array<() => void>,
    sent: [] as Pending[],
    repulls: 0,
    deferRepull: false,
    pendingRepulls: [] as Array<() => void>,
    seq: 0,
  };
  const reporter = new ToastHeightReporter({
    baseline: () => state.baseline,
    report: (request) =>
      new Promise((resolve, reject) => {
        state.sent.push({ request, resolve, reject });
      }),
    repull: () => {
      state.repulls += 1;
      if (!state.deferRepull) {
        return Promise.resolve();
      }
      return new Promise<void>((resolve) => state.pendingRepulls.push(resolve));
    },
    requestFrame: (callback) => {
      state.frames.push(callback);
      return () => {
        state.frames = state.frames.filter((item) => item !== callback);
      };
    },
    nextLayoutSeq: () => {
      state.seq += 1;
      return state.seq;
    },
    onError: () => undefined,
    documentState,
  });
  const frame = () => {
    const due = state.frames;
    state.frames = [];
    due.forEach((callback) => callback());
  };
  const answer = async (index: number, result: ReportToastSurfaceHeightResult) => {
    state.sent[index].resolve({ result });
    await flush();
  };
  return { state, reporter, frame, answer };
}

function baseline(patch: Partial<ToastHeightBaseline> = {}): ToastHeightBaseline {
  return {
    surfaceEpoch: "0123456789abcdef0123456789abcdef",
    sessionId: "session-1",
    lastToastSeq: 2,
    lastRevision: 3,
    wake: 0,
    ...patch,
  };
}

const heights = (sent: Pending[]) => sent.map((item) => item.request.contentHeight);
const seqs = (sent: Pending[]) => sent.map((item) => item.request.layoutSeq);

describe("提示高度报告", () => {
  it("旧后端（无基线）不发，沿用原布局", () => {
    const { state, reporter, frame } = harness(null);
    reporter.setHeight(140);
    frame();
    expect(state.sent).toHaveLength(0);
  });

  it("同一帧只发最后一次测量，带受信身份与水位", () => {
    const { state, reporter, frame } = harness();
    reporter.setHeight(140);
    reporter.setHeight(67.2);
    expect(state.frames).toHaveLength(1);
    frame();
    expect(state.sent.map((item) => item.request)).toEqual([
      {
        sessionId: "session-1",
        surfaceEpoch: "0123456789abcdef0123456789abcdef",
        lastToastSeq: 2,
        lastRevision: 3,
        layoutSeq: 1,
        contentHeight: 68,
      },
    ]);
  });

  it("140 缩回 68：高度变化重报且序号递增；不变则不重发", async () => {
    const { state, reporter, frame, answer } = harness();
    reporter.setHeight(140);
    frame();
    await answer(0, "applied");
    reporter.setHeight(140);
    frame();
    expect(state.sent).toHaveLength(1);
    reporter.setHeight(68);
    frame();
    expect(heights(state.sent)).toEqual([140, 68]);
    expect(seqs(state.sent)).toEqual([1, 2]);
  });

  it("空面不报；空面后新内容即使同高也重报", () => {
    const { state, reporter, frame } = harness();
    reporter.setHeight(68);
    frame();
    reporter.setHeight(null);
    frame();
    expect(state.sent).toHaveLength(1);
    reporter.setHeight(68);
    frame();
    expect(heights(state.sent)).toEqual([68, 68]);
  });

  it("水位或文档变化后重报", () => {
    const { state, reporter, frame } = harness();
    reporter.setHeight(68);
    frame();
    state.baseline = baseline({ lastRevision: 4 });
    reporter.baselineChanged();
    frame();
    state.baseline = baseline({ lastRevision: 4, surfaceEpoch: "1".repeat(32) });
    reporter.baselineChanged();
    frame();
    expect(state.sent.map((item) => [item.request.lastRevision, item.request.surfaceEpoch])).toEqual([
      [3, "0123456789abcdef0123456789abcdef"],
      [4, "0123456789abcdef0123456789abcdef"],
      [4, "1".repeat(32)],
    ]);
  });

  it("显示前先报回 inactive，不主动唤起；显示后的定向快照以新序号重报同一高度", async () => {
    const { state, reporter, frame, answer } = harness();
    reporter.setHeight(140);
    frame();
    await answer(0, "inactive");
    frame();
    expect(state.sent).toHaveLength(1);
    expect(state.repulls).toBe(0);
    state.baseline = baseline({ wake: 1 });
    reporter.baselineChanged();
    frame();
    expect(state.sent.map((item) => [item.request.layoutSeq, item.request.contentHeight])).toEqual([
      [1, 140],
      [2, 140],
    ]);
  });

  it("limited 不按回读循环重发", async () => {
    const { state, reporter, frame, answer } = harness();
    reporter.setHeight(300);
    frame();
    await answer(0, "limited");
    reporter.baselineChanged();
    frame();
    expect(state.sent).toHaveLength(1);
  });

  it("stale_state 重新拉取一次并按新基线重测；同一基线再回 stale_state 不再拉取", async () => {
    const { state, reporter, frame, answer } = harness();
    reporter.setHeight(68);
    frame();
    await answer(0, "stale_state");
    expect(state.repulls).toBe(1);
    frame();
    expect(seqs(state.sent)).toEqual([1, 2]);
    await answer(1, "stale_state");
    frame();
    expect(state.repulls).toBe(1);
    expect(state.sent).toHaveLength(2);
  });

  it.each(["inactive", "limited"] as const)(
    "stale_state 的重拉迟到：期间新报告回 %s 后不再强制重发",
    async (result) => {
      const { state, reporter, frame, answer } = harness();
      state.deferRepull = true;
      reporter.setHeight(140);
      frame();
      await answer(0, "stale_state");
      expect(state.repulls).toBe(1);
      reporter.setHeight(68);
      frame();
      await answer(1, result);
      state.pendingRepulls.forEach((resolve) => resolve());
      await flush();
      frame();
      expect(seqs(state.sent)).toEqual([1, 2]);
    },
  );

  it("stale_state 的重拉期间没有新发送时，完成后仍按新基线重测一次", async () => {
    const { state, reporter, frame, answer } = harness();
    state.deferRepull = true;
    reporter.setHeight(140);
    frame();
    await answer(0, "stale_state");
    state.baseline = baseline({ lastRevision: 4 });
    state.pendingRepulls.forEach((resolve) => resolve());
    await flush();
    frame();
    expect(seqs(state.sent)).toEqual([1, 2]);
    expect(state.sent[1].request.lastRevision).toBe(4);
  });

  it.each([
    { surfaceEpoch: "1".repeat(32) },
    { sessionId: "session-2" },
  ])("重拉跨身份完成时，旧报告不安排强制重测（%o）", async (patch) => {
    const { state, reporter, frame, answer } = harness();
    state.deferRepull = true;
    reporter.setHeight(68);
    frame();
    await answer(0, "stale_state");
    state.baseline = baseline(patch);
    state.pendingRepulls.forEach((resolve) => resolve());
    await flush();
    expect(state.frames).toHaveLength(0);
    reporter.baselineChanged();
    frame();
    expect(seqs(state.sent)).toEqual([1, 2]);
  });

  it("旧响应丢弃：已有更新报告时，迟到的 stale_state 不触发拉取", async () => {
    const { state, reporter, frame, answer } = harness();
    reporter.setHeight(140);
    frame();
    reporter.setHeight(68);
    frame();
    await answer(0, "stale_state");
    expect(state.repulls).toBe(0);
  });

  it("未注册或鉴权被拒即停用本文档的高度扩展", async () => {
    const { state, reporter, frame } = harness();
    reporter.setHeight(140);
    frame();
    state.sent[0].reject({ code: "not_implemented", message: "", command: "report_toast_surface_height" });
    await flush();
    expect(reporter.isDisabled()).toBe(true);
    reporter.setHeight(68);
    frame();
    expect(state.sent).toHaveLength(1);
  });

  it("原生内部错误不停用，也不重试旧序号；下次变化再报", async () => {
    const { state, reporter, frame } = harness();
    reporter.setHeight(140);
    frame();
    state.sent[0].reject({ code: "internal", message: "内部错误" });
    await flush();
    expect(reporter.isDisabled()).toBe(false);
    frame();
    expect(state.sent).toHaveLength(1);
    reporter.setHeight(68);
    frame();
    expect(seqs(state.sent)).toEqual([1, 2]);
  });

  it("旧拒绝晚于新成功时丢弃，不停用本文档", async () => {
    const { state, reporter, frame, answer } = harness();
    reporter.setHeight(140);
    frame();
    reporter.setHeight(68);
    frame();
    await answer(1, "applied");
    state.sent[0].reject({ code: "invalid_argument", message: "", field: "response", reason: "invalid_response_shape" });
    await flush();
    expect(reporter.isDisabled()).toBe(false);
    reporter.setHeight(72);
    frame();
    expect(seqs(state.sent)).toEqual([1, 2, 3]);
  });

  it("换代、换轮后迟到的拒绝丢弃，不停用", async () => {
    const { state, reporter, frame } = harness();
    reporter.setHeight(140);
    frame();
    state.baseline = baseline({ surfaceEpoch: "fedcba9876543210fedcba9876543210" });
    state.sent[0].reject({ code: "not_implemented", message: "", command: "report_toast_surface_height" });
    await flush();
    expect(reporter.isDisabled()).toBe(false);
    reporter.baselineChanged();
    frame();
    expect(state.sent).toHaveLength(2);
  });

  it("卸载后迟到的拒绝不停用本文档", async () => {
    const doc = { disabled: false };
    const first = harness(baseline(), doc);
    first.reporter.setHeight(140);
    first.frame();
    first.reporter.dispose();
    first.state.sent[0].reject({ code: "not_implemented", message: "", command: "report_toast_surface_height" });
    await flush();
    expect(doc.disabled).toBe(false);
  });

  it("同一文档重挂载后保持停用，换新文档才恢复", async () => {
    const doc = { disabled: false };
    const first = harness(baseline(), doc);
    first.reporter.setHeight(140);
    first.frame();
    first.state.sent[0].reject({ code: "not_implemented", message: "", command: "report_toast_surface_height" });
    await flush();
    first.reporter.dispose();
    const remounted = harness(baseline(), doc);
    remounted.reporter.setHeight(140);
    remounted.frame();
    expect(remounted.reporter.isDisabled()).toBe(true);
    expect(remounted.state.sent).toHaveLength(0);
    const fresh = harness(baseline(), { disabled: false });
    fresh.reporter.setHeight(140);
    fresh.frame();
    expect(fresh.state.sent).toHaveLength(1);
  });

  it("释放后不再发送", () => {
    const { state, reporter, frame } = harness();
    reporter.setHeight(140);
    reporter.dispose();
    frame();
    expect(state.sent).toHaveLength(0);
  });
});
