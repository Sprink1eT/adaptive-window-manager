// 提示窗空面隐藏通知（#186 契约 report_toast_surface_empty）的前端接线：
// 只有提示面全部消失（含叠放里的旧提示、退场动画结束）才报告；带已观察的最高水位；
// 首次失败即停用不重试；still_active / stale_state 不隐藏并按回带快照对账。全部用受控时钟和模拟后端。
import { act, cleanup, render } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";

import type { AutoFitToastClient } from "../ipc/m3a-auto-fit-client";
import { MockAutoFitBackend, sampleToast } from "../ipc/m3a-auto-fit-mock";
import type {
  AutoFitToastSnapshot,
  ReportToastSurfaceEmptyRequest,
  ReportToastSurfaceEmptyResponse,
} from "../ipc/m3a-auto-fit-shapes";
import { ManualClock, flush } from "./test-clock";
import { AutoFitToastController } from "./toast-controller";
import { ToastHost } from "./ToastHost";

afterEach(cleanup);

/** 样例提示 toast-1 的签发时刻；有效期到 ISSUED + 10000。 */
const ISSUED = 1760000001000;
const SIZE = { width: 1280, height: 900 };

type Reply = (request: ReportToastSurfaceEmptyRequest) => Promise<ReportToastSurfaceEmptyResponse>;

interface Harness {
  clock: ManualClock;
  backend: MockAutoFitBackend;
  controller: AutoFitToastController;
  reports: ReportToastSurfaceEmptyRequest[];
  pulls: number;
  errors: string[];
}

/** 记下每次空面报告的请求；override 可替换后端对这条命令的回复。 */
function recording(
  backend: MockAutoFitBackend,
  h: { reports: ReportToastSurfaceEmptyRequest[]; pulls: number },
  override?: Reply,
) {
  const base = backend.toastClient();
  const client: AutoFitToastClient = {
    ...base,
    getToastState: () => {
      h.pulls += 1;
      return base.getToastState();
    },
    reportToastSurfaceEmpty: (request) => {
      h.reports.push(request);
      return override === undefined ? base.reportToastSurfaceEmpty(request) : override(request);
    },
  };
  return client;
}

async function setup(
  options: { initialToast?: AutoFitToastSnapshot | null; override?: Reply; backendTimers?: boolean } = {},
): Promise<Harness> {
  const clock = new ManualClock(ISSUED + 1000);
  const backend = new MockAutoFitBackend({
    nowMs: clock.now,
    // backendTimers: false 时后端不自己到期推进，只有前端本地定时器收起（模拟两端时钟不齐）。
    schedule: options.backendTimers === false ? null : clock.setTimer,
    initialToast: options.initialToast,
  });
  const state = { reports: [] as ReportToastSurfaceEmptyRequest[], pulls: 0 };
  const errors: string[] = [];
  const controller = new AutoFitToastController({
    client: recording(backend, state, options.override),
    now: clock.now,
    setTimer: clock.setTimer,
    undoneHoldMs: 1000,
    fadeMs: 0,
    onError: (operation) => errors.push(operation),
  });
  await controller.start();
  await flush();
  return {
    clock,
    backend,
    controller,
    errors,
    get reports() {
      return state.reports;
    },
    get pulls() {
      return state.pulls;
    },
  };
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

describe("空面隐藏通知：何时报告", () => {
  it("提示到期收起后报告已观察的最高水位，后端确认隐藏", async () => {
    const h = await setup();
    await advance(h.clock, 9000); // ISSUED + 10000：后端推送 expired（修订 2）
    expect(h.controller.view().kind).toBe("hidden");
    await step(() => h.controller.reportSurfaceEmpty());
    expect(h.reports).toEqual([{ surfaceEpoch: "11111111111111111111111111111111", sessionId: "session-1", lastToastSeq: 1, lastRevision: 2 }]);
    expect(h.backend.surfaceHiddenCount).toBe(1);
  });

  it("仍有内容时不报告", async () => {
    const h = await setup();
    await step(() => h.controller.reportSurfaceEmpty());
    expect(h.reports).toEqual([]);
  });

  it("叠放里的旧提示还在跑：新的一条先收起也不报告；旧的到期后才报告", async () => {
    const h = await setup();
    await advance(h.clock, 3000); // 旧的一条还剩 6 秒
    await step(() => h.backend.fitNewWindow(SIZE));
    await step(() => h.controller.clickUndo());
    await advance(h.clock, 1000); // “已撤销”停留结束，当前一轮收起
    expect(h.controller.view().kind).toBe("hidden");
    await step(() => h.controller.reportSurfaceEmpty());
    expect(h.reports).toEqual([]);

    await advance(h.clock, 6000);
    await step(() => h.controller.reportSurfaceEmpty());
    const latest = (await h.backend.toastClient().getToastState()).toast as AutoFitToastSnapshot;
    expect(h.reports).toEqual([
      { surfaceEpoch: "11111111111111111111111111111111", sessionId: "session-1", lastToastSeq: latest.toastSeq, lastRevision: latest.revision },
    ]);
    expect(h.backend.surfaceHiddenCount).toBe(1);
  });

  it("撤销失败的旧提示留着时不报告；它收起后才报告", async () => {
    const h = await setup();
    h.backend.setNextUndoOutcome("moved_by_user");
    await step(() => h.controller.clickUndo());
    const failed = (await h.backend.toastClient().getToastState()).toast as AutoFitToastSnapshot;
    await step(() => h.backend.fitNewWindow(SIZE));
    await advance(h.clock, 30_000);
    expect(h.controller.view().kind).toBe("hidden");
    await step(() => h.controller.reportSurfaceEmpty());
    expect(h.reports).toEqual([]);

    await step(() =>
      h.controller.applyPush({ ...failed, revision: failed.revision + 1, phase: "closed", failureCategory: undefined }),
    );
    await step(() => h.controller.reportSurfaceEmpty());
    expect(h.reports).toHaveLength(1);
    expect(h.reports[0].lastToastSeq).toBeGreaterThan(failed.toastSeq);
  });

  it("同一水位只报告一次", async () => {
    const h = await setup();
    await advance(h.clock, 9000);
    await step(() => h.controller.reportSurfaceEmpty());
    await step(() => h.controller.reportSurfaceEmpty());
    expect(h.reports).toHaveLength(1);
  });

  it("没见过任何提示（拉取为 null，无会话可报）时不报告", async () => {
    const h = await setup({ initialToast: null });
    expect(h.controller.view().kind).toBe("hidden");
    await step(() => h.controller.reportSurfaceEmpty());
    expect(h.reports).toEqual([]);
  });

  it("未同步（订阅失败）时不报告", async () => {
    const clock = new ManualClock(ISSUED + 1000);
    const backend = new MockAutoFitBackend({ nowMs: clock.now, schedule: clock.setTimer });
    const reports: ReportToastSurfaceEmptyRequest[] = [];
    const controller = new AutoFitToastController({
      client: {
        ...backend.toastClient(),
        onToastChanged: () => Promise.reject({ code: "internal", message: "transport" }),
        reportToastSurfaceEmpty: (request) => (
          reports.push(request),
          backend.toastClient().reportToastSurfaceEmpty(request)
        ),
      },
      now: clock.now,
      setTimer: clock.setTimer,
      onError: () => undefined,
    });
    await controller.start();
    await flush();
    controller.reportSurfaceEmpty();
    await flush();
    expect(reports).toEqual([]);
    controller.dispose();
  });
});

describe("空面隐藏通知：安全降级", () => {
  it("旧后端未注册（not_implemented）：首次失败即停用，之后不再调用", async () => {
    const h = await setup();
    h.backend.setSurfaceEmptySupported(false);
    await advance(h.clock, 9000);
    await step(() => h.controller.reportSurfaceEmpty());
    expect(h.reports).toHaveLength(1);
    expect(h.controller.surfaceReportState().available).toBe(false);
    expect(h.errors).toContain("report_toast_surface_empty");

    // 之后又有新提示出现并收起：不再尝试。
    h.backend.setSurfaceEmptySupported(true);
    await step(() => h.backend.fitNewWindow(SIZE));
    await advance(h.clock, 11_000);
    await step(() => h.controller.reportSurfaceEmpty());
    expect(h.reports).toHaveLength(1);
  });

  it("其他失败（未知命令、未授权、响应形状不合）同样停用", async () => {
    for (const error of [
      { code: "internal", message: "内部错误" },
      { code: "invalid_argument", message: "请求不合契约", field: "caller", reason: "unauthorized_caller" },
      { code: "invalid_argument", message: "请求不合契约", field: "response", reason: "contract_validation_failed" },
    ]) {
      const h = await setup({ override: () => Promise.reject(error) });
      await advance(h.clock, 9000);
      await step(() => h.controller.reportSurfaceEmpty());
      expect(h.controller.surfaceReportState().available).toBe(false);
      await step(() => h.backend.fitNewWindow(SIZE));
      await advance(h.clock, 11_000);
      await step(() => h.controller.reportSurfaceEmpty());
      expect(h.reports).toHaveLength(1);
      h.controller.dispose();
    }
  });
});

describe("空面隐藏通知：still_active / stale_state 对账", () => {
  it("本地已到期而后端仍是 shown：still_active 回带更新修订时不隐藏，提示重新显示", async () => {
    let backendShown: AutoFitToastSnapshot | null = null;
    const h = await setup({
      backendTimers: false,
      override: async () => ({ result: "still_active", toast: backendShown }),
    });
    await advance(h.clock, 9000); // 只有前端本地定时器收起
    expect(h.controller.view().kind).toBe("hidden");
    const seen = h.controller.inspect().toast as AutoFitToastSnapshot;
    expect(seen.phase).toBe("shown");
    // 后端那边一条迟到的 hold 让提示延长了（修订前进、截止时刻后移）。
    backendShown = {
      ...seen,
      phase: "shown",
      held: true,
      revision: seen.revision + 1,
      expiresAtMs: h.clock.now() + 5000,
    };
    await step(() => h.controller.reportSurfaceEmpty());
    expect(h.backend.surfaceHiddenCount).toBe(0);
    expect(h.controller.view()).toMatchObject({ kind: "shown", toastId: seen.toastId });
  });

  it("still_active 回带同一修订：不隐藏、不复活、不反复报告（之后靠后端超时兜底）", async () => {
    const h = await setup({
      backendTimers: false,
      override: async () => ({ result: "still_active", toast: h.controller.inspect().toast }),
    });
    await advance(h.clock, 9000);
    await step(() => h.controller.reportSurfaceEmpty());
    await step(() => h.controller.reportSurfaceEmpty());
    expect(h.reports).toHaveLength(1);
    expect(h.controller.view().kind).toBe("hidden");
  });

  it("stale_state 回带新一轮：不隐藏，新提示显示出来", async () => {
    const h = await setup({
      override: async () => ({
        result: "stale_state",
        toast: {
          ...sampleToast(),
          toastId: "toast-9",
          toastSeq: 9,
          undoToken: "t9",
          issuedAtMs: ISSUED + 10_000,
          expiresAtMs: ISSUED + 20_000,
        },
      }),
    });
    await advance(h.clock, 9000);
    await step(() => h.controller.reportSurfaceEmpty());
    expect(h.reports).toHaveLength(1);
    expect(h.controller.view()).toMatchObject({ kind: "shown", toastId: "toast-9" });
  });

  it("stale_state 回带同轮终态的更高修订：对账后仍为空面，按新水位再报一次", async () => {
    const answers: ReportToastSurfaceEmptyResponse[] = [];
    const h = await setup({ override: async () => answers.shift() as ReportToastSurfaceEmptyResponse });
    await advance(h.clock, 9000);
    const seen = h.controller.inspect().toast as AutoFitToastSnapshot;
    const newer = { ...seen, revision: seen.revision + 1, changedAtMs: h.clock.now() };
    answers.push({ result: "stale_state", toast: newer }, { result: "hidden", toast: newer });
    await step(() => h.controller.reportSurfaceEmpty());
    expect(h.reports.map((r) => r.lastRevision)).toEqual([seen.revision, seen.revision + 1]);
  });

  it("stale_state 且无快照（会话不合）：不隐藏，可信拉取一次重建基线", async () => {
    const h = await setup({ override: async () => ({ result: "stale_state", toast: null }) });
    await advance(h.clock, 9000);
    const before = h.pulls;
    await step(() => h.controller.reportSurfaceEmpty());
    expect(h.pulls).toBe(before + 1);
    // 拉回的仍是同一水位：不再重复报告。
    expect(h.reports).toHaveLength(1);
  });
});

describe("空面隐藏通知：宿主接线", () => {
  it("真实提示窗（reportSurfaceEmpty）在退场结束后报告一次；不开时不报告", async () => {
    for (const enabled of [true, false]) {
      const clock = new ManualClock(ISSUED + 1000);
      const backend = new MockAutoFitBackend({ nowMs: clock.now, schedule: clock.setTimer });
      const state = { reports: [] as ReportToastSurfaceEmptyRequest[], pulls: 0 };
      const client = recording(backend, state);
      const view = render(
        <ToastHost
          client={client}
          now={clock.now}
          setTimer={clock.setTimer}
          forceReducedMotion
          reportSurfaceEmpty={enabled}
        />,
      );
      await act(async () => {
        await flush();
      });
      await advance(clock, 9000);
      await advance(clock, 0);
      expect(document.querySelector(".toast-card")).toBeNull();
      expect(state.reports).toHaveLength(enabled ? 1 : 0);
      expect(backend.surfaceHiddenCount).toBe(enabled ? 1 : 0);
      view.unmount();
    }
  });
});
