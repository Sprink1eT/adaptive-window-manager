// 空面报告与在途响应的竞态（#189 第二阶段返修）：请求完成顺序由测试手动放行，
// 时钟用受控时钟，宿主用真实 ToastHost 和非零退场动画，复现 Hydrogen 独审退回的两项缺陷并锁住修复。
import { act, cleanup, render } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";

import type { AutoFitToastClient } from "../ipc/m3a-auto-fit-client";
import { sampleToast } from "../ipc/m3a-auto-fit-mock";
import type {
  AutoFitToastSnapshot,
  GetAutoFitToastStateResponse,
  ReportToastSurfaceEmptyRequest,
  ReportToastSurfaceEmptyResponse,
  UndoAutoFitToastResponse,
} from "../ipc/m3a-auto-fit-shapes";
import { tokens } from "../../tokens";
import { ManualClock, flush } from "./test-clock";
import { AutoFitToastController } from "./toast-controller";
import { ToastHost } from "./ToastHost";

afterEach(cleanup);

const LIFETIME_MS = 10_000;
/** 普通动效下的退场时长；ToastHost 不强制减动时用它。 */
const EXIT_MS = tokens.motion.panelMs;

interface Deferred<T> {
  resolve: (value: T) => void;
  promise: Promise<T>;
}

function deferred<T>(): Deferred<T> {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((done) => {
    resolve = done;
  });
  return { resolve, promise };
}

/** 一条手动放行的后端：首次拉取回 first，之后的拉取与每次空面报告都排队等测试放行。 */
function manualBackend(first: AutoFitToastSnapshot) {
  const reports: ReportToastSurfaceEmptyRequest[] = [];
  const answers: Deferred<ReportToastSurfaceEmptyResponse>[] = [];
  const pulls: Deferred<GetAutoFitToastStateResponse>[] = [];
  const undos: Deferred<UndoAutoFitToastResponse>[] = [];
  let emit: (toast: AutoFitToastSnapshot) => void = () => undefined;
  let pullCount = 0;
  const client: AutoFitToastClient = {
    getToastState: () => {
      pullCount += 1;
      if (pullCount === 1) {
        return Promise.resolve({ surfaceEpoch: "11111111111111111111111111111111", toast: first });
      }
      const next = deferred<GetAutoFitToastStateResponse>();
      pulls.push(next);
      return next.promise;
    },
    onToastChanged: async (handler) => {
      emit = handler;
      return () => undefined;
    },
    reportToastSurfaceEmpty: (request) => {
      reports.push(request);
      const next = deferred<ReportToastSurfaceEmptyResponse>();
      answers.push(next);
      return next.promise;
    },
    undoToast: () => {
      const next = deferred<UndoAutoFitToastResponse>();
      undos.push(next);
      return next.promise;
    },
    setToastHold: () => Promise.reject(new Error("测试不应发悬停")),
    openMainForUndo: () => Promise.reject(new Error("测试不应开主窗")),
  };
  return {
    client,
    reports,
    answers,
    pulls,
    undos,
    emit: (toast: AutoFitToastSnapshot) => emit(toast),
  };
}

/** 同会话下一轮：在 atMs 签发，寿命 10 秒。 */
function nextRound(base: AutoFitToastSnapshot, toastSeq: number, atMs: number): AutoFitToastSnapshot {
  return {
    ...base,
    toastSeq,
    toastId: `toast-${toastSeq}`,
    undoToken: `undo-token-toast-${toastSeq}`,
    revision: 1,
    phase: "shown",
    issuedAtMs: atMs,
    changedAtMs: atMs,
    expiresAtMs: atMs + LIFETIME_MS,
  };
}

function expired(toast: AutoFitToastSnapshot): AutoFitToastSnapshot {
  return { ...toast, phase: "expired", revision: toast.revision + 1, changedAtMs: toast.expiresAtMs as number };
}

/** 真实 ToastHost + 非零退场：首轮到期并退场完毕，第一条空面报告已发出、尚未返回。 */
async function hostWithFirstReportInFlight() {
  const first = sampleToast();
  const clock = new ManualClock(first.issuedAtMs);
  const backend = manualBackend(first);
  const view = render(
    <ToastHost client={backend.client} reportSurfaceEmpty now={clock.now} setTimer={clock.setTimer} />,
  );
  const step = async (ms: number, action: () => void = () => undefined) => {
    await act(async () => {
      clock.advance(ms);
      action();
      await flush();
    });
  };
  const card = () => view.container.querySelector(".toast-card");
  await step(0);
  await step(LIFETIME_MS);
  expect(backend.reports).toHaveLength(0); // 退场动画还没结束
  await step(EXIT_MS);
  expect(backend.reports).toHaveLength(1);
  return { first, clock, backend, step, card };
}

describe("在途报告期间又有新一轮", () => {
  it("旧 hidden 在新一轮退场完毕后才到：按新水位补报一次", async () => {
    const h = await hostWithFirstReportInFlight();
    const second = nextRound(h.first, 2, h.clock.now());
    await h.step(0, () => h.backend.emit(second));
    expect(h.card()).not.toBeNull();
    await h.step(LIFETIME_MS);
    await h.step(EXIT_MS); // 退场定时器在到期重渲染后才排上，须分两步推进
    expect(h.card()).toBeNull();
    await h.step(0, () => h.backend.answers[0].resolve({ result: "hidden", toast: expired(h.first) }));
    expect(h.backend.reports.map((r) => [r.lastToastSeq, r.lastRevision])).toEqual([
      [1, 1],
      [2, 1],
    ]);
  });

  it("旧 hidden 在新一轮退场动画中到：动画结束前不补报，结束后只报一次", async () => {
    const h = await hostWithFirstReportInFlight();
    const second = nextRound(h.first, 2, h.clock.now());
    await h.step(0, () => h.backend.emit(second));
    await h.step(LIFETIME_MS); // 第二轮到期，进入退场动画
    expect(h.card()).not.toBeNull();
    await h.step(0, () => h.backend.answers[0].resolve({ result: "hidden", toast: expired(h.first) }));
    expect(h.backend.reports).toHaveLength(1);
    await h.step(EXIT_MS - 1);
    expect(h.backend.reports).toHaveLength(1);
    await h.step(1);
    expect(h.card()).toBeNull();
    expect(h.backend.reports.map((r) => r.lastToastSeq)).toEqual([1, 2]);
    await h.step(0, () => h.backend.answers[1].resolve({ result: "hidden", toast: second }));
    expect(h.backend.reports).toHaveLength(2);
  });

  it("新一轮还显示着时旧 hidden 到：不补报；它退场后才报", async () => {
    const h = await hostWithFirstReportInFlight();
    const second = nextRound(h.first, 2, h.clock.now());
    await h.step(0, () => h.backend.emit(second));
    await h.step(0, () => h.backend.answers[0].resolve({ result: "hidden", toast: expired(h.first) }));
    expect(h.card()).not.toBeNull();
    expect(h.backend.reports).toHaveLength(1);
    await h.step(LIFETIME_MS);
    await h.step(EXIT_MS); // 退场定时器在到期重渲染后才排上，须分两步推进
    expect(h.backend.reports.map((r) => r.lastToastSeq)).toEqual([1, 2]);
  });

  it("hidden 自己把同轮推进为 expired（修订 +1）：不当作新水位，不循环补报", async () => {
    const h = await hostWithFirstReportInFlight();
    await h.step(0, () => h.backend.answers[0].resolve({ result: "hidden", toast: expired(h.first) }));
    await h.step(0, () => h.backend.emit(expired(h.first))); // 后端随后的推送与回带相同
    await h.step(LIFETIME_MS);
    expect(h.backend.reports).toEqual([{ surfaceEpoch: "11111111111111111111111111111111", sessionId: h.first.sessionId, lastToastSeq: 1, lastRevision: 1 }]);
  });
});

describe("会话不合（stale_state + null）", () => {
  it("补拉为空：复位旧会话基线，接纳新会话 toastSeq 1 的第一条推送，退场后按新会话报告", async () => {
    const h = await hostWithFirstReportInFlight();
    await h.step(0, () => h.backend.answers[0].resolve({ result: "stale_state", toast: null }));
    expect(h.backend.pulls).toHaveLength(1);
    await h.step(0, () => h.backend.pulls[0].resolve({ surfaceEpoch: "11111111111111111111111111111111", toast: null }));
    expect(h.backend.reports).toHaveLength(1);

    const fresh = { ...nextRound(h.first, 1, h.clock.now()), sessionId: "session-2" };
    await h.step(0, () => h.backend.emit(fresh));
    expect(h.card()).not.toBeNull();
    await h.step(LIFETIME_MS);
    await h.step(EXIT_MS); // 退场定时器在到期重渲染后才排上，须分两步推进
    expect(h.backend.reports.at(-1)).toEqual({ surfaceEpoch: "11111111111111111111111111111111", sessionId: "session-2", lastToastSeq: 1, lastRevision: 1 });
  });

  it("补拉在途时收到有效新一轮：迟到的空结果不擦掉它", async () => {
    const h = await hostWithFirstReportInFlight();
    await h.step(0, () => h.backend.answers[0].resolve({ result: "stale_state", toast: null }));
    const second = nextRound(h.first, 2, h.clock.now());
    await h.step(0, () => h.backend.emit(second));
    await h.step(0, () => h.backend.pulls[0].resolve({ surfaceEpoch: "11111111111111111111111111111111", toast: null }));
    expect(h.card()).not.toBeNull();
  });

  it("报告在途时先收到新一轮，迟到的 stale_state + null 与空补拉不擦掉它", async () => {
    const h = await hostWithFirstReportInFlight();
    const second = nextRound(h.first, 2, h.clock.now());
    await h.step(0, () => h.backend.emit(second));
    await h.step(0, () => h.backend.answers[0].resolve({ result: "stale_state", toast: null }));
    await h.step(0, () => h.backend.pulls[0].resolve({ surfaceEpoch: "11111111111111111111111111111111", toast: null }));
    expect(h.card()).not.toBeNull();
  });

  it("补拉回新会话快照：按可信拉取切会话", async () => {
    const h = await hostWithFirstReportInFlight();
    await h.step(0, () => h.backend.answers[0].resolve({ result: "stale_state", toast: null }));
    const fresh = { ...nextRound(h.first, 1, h.clock.now()), sessionId: "session-2" };
    await h.step(0, () => h.backend.pulls[0].resolve({ surfaceEpoch: "11111111111111111111111111111111", toast: fresh }));
    expect(h.card()).not.toBeNull();
  });
});

describe("会话复位后旧会话的迟到响应", () => {
  it("旧会话的撤销响应在复位后才到：不复活旧提示，也不影响新会话", async () => {
    const first = sampleToast();
    const clock = new ManualClock(first.issuedAtMs);
    const backend = manualBackend(first);
    const controller = new AutoFitToastController({
      client: backend.client,
      now: clock.now,
      setTimer: clock.setTimer,
      fadeMs: 0,
    });
    await controller.start();
    clock.advance(LIFETIME_MS - 1);
    controller.clickUndo(); // 截止前一刻点撤销，响应迟迟不回
    clock.advance(1);
    expect(controller.view().kind).toBe("hidden");
    controller.reportSurfaceEmpty();
    await flush();
    backend.answers[0].resolve({ result: "stale_state", toast: null });
    await flush();
    backend.pulls[0].resolve({ surfaceEpoch: "11111111111111111111111111111111", toast: null });
    await flush();
    expect(controller.inspect()).toMatchObject({ toast: null, pendingUndoToastId: null });

    backend.undos[0].resolve({
      result: "undone",
      toast: { ...first, phase: "consumed", revision: 2, expiresAtMs: null },
    });
    await flush();
    expect(controller.view().kind).toBe("hidden");
    expect(controller.inspect().toast).toBeNull();

    const fresh = { ...nextRound(first, 1, clock.now()), sessionId: "session-2" };
    controller.applyPush(fresh);
    expect(controller.view()).toMatchObject({ kind: "shown", toastId: "toast-1", undoPending: false });
    controller.dispose();
  });
});

describe("同轮到期推进后补报（用户 12-15 决定：不加定时器，只补报一次）", () => {
  /** 后端对同修订回 still_active、对更高修订回 hidden；reply 可换成手动放行。 */
  async function hostWithStillActive(options: { exitMs?: number; reply?: (r: ReportToastSurfaceEmptyRequest) => Promise<ReportToastSurfaceEmptyResponse> } = {}) {
    const first = sampleToast();
    const clock = new ManualClock(first.issuedAtMs);
    const reports: ReportToastSurfaceEmptyRequest[] = [];
    const answers: ReportToastSurfaceEmptyResponse[] = [];
    let emit: (toast: AutoFitToastSnapshot) => void = () => undefined;
    const client: AutoFitToastClient = {
      getToastState: async () => ({ toast: first, surfaceEpoch: "11111111111111111111111111111111" }),
      onToastChanged: async (handler) => {
        emit = handler;
        return () => undefined;
      },
      reportToastSurfaceEmpty: (request) => {
        reports.push(request);
        if (options.reply !== undefined) {
          return options.reply(request);
        }
        const answer: ReportToastSurfaceEmptyResponse =
          request.lastRevision === first.revision
            ? { result: "still_active", toast: first }
            : { result: "hidden", toast: expired(first) };
        answers.push(answer);
        return Promise.resolve(answer);
      },
      undoToast: () => Promise.reject(new Error("测试不应撤销")),
      setToastHold: () => Promise.reject(new Error("测试不应发悬停")),
      openMainForUndo: () => Promise.reject(new Error("测试不应开主窗")),
    };
    const view = render(
      <ToastHost
        client={client}
        reportSurfaceEmpty
        forceReducedMotion={options.exitMs === undefined}
        now={clock.now}
        setTimer={clock.setTimer}
      />,
    );
    const step = async (ms: number, action: () => void = () => undefined) => {
      await act(async () => {
        clock.advance(ms);
        action();
        await flush();
      });
    };
    await step(0);
    return { first, clock, reports, answers, step, emit: (t: AutoFitToastSnapshot) => emit(t), view };
  }

  it("still_active 回来后才收到 expired 修订 2：补报一次，后端回 hidden", async () => {
    const h = await hostWithStillActive();
    await h.step(LIFETIME_MS);
    expect(h.reports).toHaveLength(1);
    await h.step(1, () => h.emit(expired(h.first)));
    await h.step(65_000);
    expect(h.reports.map((r) => r.lastRevision)).toEqual([1, 2]);
    expect(h.answers.map((a) => a.result)).toEqual(["still_active", "hidden"]);
  });

  it("expired 修订 2 先于同修订 still_active 到：响应回来后补报一次", async () => {
    const pending: Deferred<ReportToastSurfaceEmptyResponse>[] = [];
    const h = await hostWithStillActive({
      reply: () => {
        const next = deferred<ReportToastSurfaceEmptyResponse>();
        pending.push(next);
        return next.promise;
      },
    });
    await h.step(LIFETIME_MS);
    await h.step(1, () => h.emit(expired(h.first)));
    expect(h.reports).toHaveLength(1);
    await h.step(0, () => pending[0].resolve({ result: "still_active", toast: h.first }));
    expect(h.reports.map((r) => r.lastRevision)).toEqual([1, 2]);
    await h.step(0, () => pending[1].resolve({ result: "hidden", toast: expired(h.first) }));
    await h.step(65_000);
    expect(h.reports).toHaveLength(2);
  });

  it("重复或更旧的修订、换轮推送不补报", async () => {
    const h = await hostWithStillActive();
    await h.step(LIFETIME_MS);
    await h.step(1, () => h.emit(h.first)); // 同修订重复
    await h.step(1, () => h.emit({ ...h.first, phase: "expired" })); // 同修订
    expect(h.reports).toHaveLength(1);
    const later = nextRound(h.first, 2, h.clock.now() - LIFETIME_MS);
    await h.step(1, () => h.emit({ ...later, phase: "expired", revision: 2 })); // 已换轮且到场即终态
    await h.step(65_000);
    expect(h.reports.map((r) => r.lastToastSeq)).toEqual([1]);
  });

  it("退场动画中收到 expired 修订 2：动画结束后只按修订 2 报一次", async () => {
    const h = await hostWithStillActive({ exitMs: EXIT_MS });
    await h.step(LIFETIME_MS); // 本地到期，退场动画开始
    await h.step(1, () => h.emit(expired(h.first)));
    expect(h.reports).toHaveLength(0);
    await h.step(EXIT_MS);
    await h.step(65_000);
    expect(h.reports.map((r) => r.lastRevision)).toEqual([2]);
  });

  it("空面报告已停用：expired 修订 2 不再调用", async () => {
    const h = await hostWithStillActive({ reply: () => Promise.reject({ code: "internal", message: "内部错误" }) });
    await h.step(LIFETIME_MS);
    await h.step(1, () => h.emit(expired(h.first)));
    await h.step(65_000);
    expect(h.reports).toHaveLength(1);
  });

  it("叠放里还有旧卡：同轮 expired 推送不报；旧卡到期后按最新水位报一次", async () => {
    const first = sampleToast();
    const clock = new ManualClock(first.issuedAtMs);
    const reports: ReportToastSurfaceEmptyRequest[] = [];
    let emit: (toast: AutoFitToastSnapshot) => void = () => undefined;
    const controller = new AutoFitToastController({
      client: {
        getToastState: async () => ({ toast: first, surfaceEpoch: "11111111111111111111111111111111" }),
        onToastChanged: async (handler) => {
          emit = handler;
          return () => undefined;
        },
        reportToastSurfaceEmpty: async (request) => {
          reports.push(request);
          return { result: "hidden", toast: null };
        },
        undoToast: () => Promise.reject(new Error("测试不应撤销")),
        setToastHold: () => Promise.reject(new Error("测试不应发悬停")),
        openMainForUndo: () => Promise.reject(new Error("测试不应开主窗")),
      },
      now: clock.now,
      setTimer: clock.setTimer,
      fadeMs: 0,
    });
    await controller.start();
    controller.reportSurfaceEmpty(); // 宿主曾报空面（例如更早一轮）；此刻有内容，不发
    clock.advance(3000);
    // 第二轮签发时就已缩短到 1 秒，旧的一条还剩 6 秒。
    const second = { ...nextRound(first, 2, clock.now()), expiresAtMs: clock.now() + 1000 };
    emit(second);
    clock.advance(1000);
    emit(expired(second));
    await flush();
    expect(controller.retainedViews()).toHaveLength(1);
    expect(reports).toHaveLength(0);
    clock.advance(6000);
    controller.reportSurfaceEmpty();
    await flush();
    expect(reports).toEqual([{ surfaceEpoch: "11111111111111111111111111111111", sessionId: first.sessionId, lastToastSeq: 2, lastRevision: 2 }]);
    controller.dispose();
  });
});

/** 受控器 + 手动后端：旧会话 toast-1 截止前一刻点撤销（响应挂起），到期后报空面，第一条报告在途。 */
async function controllerWithUndoInFlight() {
  const first = sampleToast();
  const clock = new ManualClock(first.issuedAtMs);
  const backend = manualBackend(first);
  const controller = new AutoFitToastController({
    client: backend.client,
    now: clock.now,
    setTimer: clock.setTimer,
    fadeMs: 0,
  });
  await controller.start();
  clock.advance(LIFETIME_MS - 1);
  controller.clickUndo();
  clock.advance(1);
  expect(controller.view().kind).toBe("hidden");
  controller.reportSurfaceEmpty();
  await flush();
  expect(backend.reports).toHaveLength(1);
  return { first, clock, backend, controller };
}

/** 新会话第一条：后端按 toastSeq 生成 toastId，与旧会话同号（#170 auto_fit_toast.rs）。 */
function freshSession(first: AutoFitToastSnapshot, atMs: number): AutoFitToastSnapshot {
  return { ...nextRound(first, 1, atMs), sessionId: "session-2" };
}

describe("可信拉取换会话时隔离旧会话（#189 第三轮）", () => {
  it("补拉为非空新会话：旧撤销在途不锁新卡，旧撤销 stale_state + null 不擦同号新提示", async () => {
    const h = await controllerWithUndoInFlight();
    h.backend.answers[0].resolve({ result: "stale_state", toast: null });
    await flush();
    const fresh = freshSession(h.first, h.clock.now());
    h.backend.pulls[0].resolve({ surfaceEpoch: "11111111111111111111111111111111", toast: fresh });
    await flush();
    expect(h.controller.view()).toMatchObject({ kind: "shown", toastId: "toast-1", undoPending: false });
    expect(h.controller.inspect()).toMatchObject({ pendingUndoToastId: null, toast: { sessionId: "session-2" } });

    h.backend.undos[0].resolve({ result: "stale_state", toast: null });
    await flush();
    expect(h.controller.view()).toMatchObject({ kind: "shown", toastId: "toast-1", undoPending: false });
    expect(h.controller.inspect().toast?.sessionId).toBe("session-2");

    h.controller.clickUndo(); // 新卡的撤销可用，发往新会话
    expect(h.backend.undos).toHaveLength(2);
    expect(h.controller.view()).toMatchObject({ kind: "shown", undoPending: true });
    expect(h.backend.reports).toHaveLength(1); // 换会话过程中没有错误的空面报告
    h.controller.dispose();
  });

  it("补拉为非空新会话：旧撤销迟到的 undone 不把同号新提示当作已撤销", async () => {
    const h = await controllerWithUndoInFlight();
    h.backend.answers[0].resolve({ result: "stale_state", toast: null });
    await flush();
    const fresh = freshSession(h.first, h.clock.now());
    h.backend.pulls[0].resolve({ surfaceEpoch: "11111111111111111111111111111111", toast: fresh });
    await flush();
    h.backend.undos[0].resolve({
      result: "undone",
      toast: { ...h.first, phase: "consumed", revision: 2, expiresAtMs: null },
    });
    await flush();
    h.controller.applyPush({ ...fresh, phase: "consumed", revision: 2, expiresAtMs: null });
    expect(h.controller.view().kind).toBe("hidden"); // 不是“已撤销”：新会话这条不是本窗撤销的
    h.controller.dispose();
  });

  it("换会话后新提示到期收起：按新会话水位报告一次，旧水位不挡去重", async () => {
    const h = await controllerWithUndoInFlight();
    h.backend.answers[0].resolve({ result: "stale_state", toast: null });
    await flush();
    // 新会话同号同修订，水位数字与旧会话已报的 (1,1) 相同。
    h.backend.pulls[0].resolve({ surfaceEpoch: "11111111111111111111111111111111", toast: freshSession(h.first, h.clock.now()) });
    await flush();
    h.clock.advance(LIFETIME_MS);
    h.controller.reportSurfaceEmpty();
    await flush();
    expect(h.backend.reports.map((r) => r.sessionId)).toEqual(["session-1", "session-2"]);
    h.controller.dispose();
  });

  it("推送不能切换已知会话", async () => {
    const h = await controllerWithUndoInFlight();
    h.controller.applyPush(freshSession(h.first, h.clock.now()));
    expect(h.controller.view().kind).toBe("hidden");
    expect(h.controller.inspect().toast?.sessionId).toBe("session-1");
    h.controller.dispose();
  });
});

describe("迟到命令响应先推进同轮 expired（Sonnet P2）", () => {
  async function stillActiveThenLateUndo() {
    const h = await controllerWithUndoInFlight();
    h.backend.answers[0].resolve({ result: "still_active", toast: h.first });
    await flush();
    expect(h.backend.reports).toHaveLength(1);
    return h;
  }

  it("迟到撤销响应带 expired 修订 2 后，同修订 expired 推送到：补报一次", async () => {
    const h = await stillActiveThenLateUndo();
    h.backend.undos[0].resolve({ result: "expired", toast: expired(h.first) });
    await flush();
    expect(h.backend.reports).toHaveLength(1); // 命令响应本身不触发补报
    h.controller.applyPush(expired(h.first));
    await flush();
    expect(h.backend.reports.map((r) => r.lastRevision)).toEqual([1, 2]);
    h.backend.answers[1].resolve({ result: "hidden", toast: expired(h.first) });
    await flush();
    h.controller.applyPush(expired(h.first));
    await flush();
    expect(h.backend.reports).toHaveLength(2);
    h.controller.dispose();
  });

  it("expired 推送先到、迟到撤销响应后到：只补报一次", async () => {
    const h = await stillActiveThenLateUndo();
    h.controller.applyPush(expired(h.first));
    await flush();
    expect(h.backend.reports.map((r) => r.lastRevision)).toEqual([1, 2]);
    h.backend.undos[0].resolve({ result: "expired", toast: expired(h.first) });
    await flush();
    h.backend.answers[1].resolve({ result: "hidden", toast: expired(h.first) });
    await flush();
    expect(h.backend.reports).toHaveLength(2);
    h.controller.dispose();
  });
});

describe("对账拉取在途时收到跨会话推送（Sonnet P3）", () => {
  it("推送被拒、空补拉复位后再可信拉取一次，接回新会话首推", async () => {
    const h = await hostWithFirstReportInFlight();
    await h.step(0, () => h.backend.answers[0].resolve({ result: "stale_state", toast: null }));
    const fresh = freshSession(h.first, h.clock.now());
    await h.step(0, () => h.backend.emit(fresh)); // 错会话推送：按契约拒绝
    expect(h.card()).toBeNull();
    await h.step(0, () => h.backend.pulls[0].resolve({ surfaceEpoch: "11111111111111111111111111111111", toast: null }));
    expect(h.backend.pulls).toHaveLength(2);
    await h.step(0, () => h.backend.pulls[1].resolve({ surfaceEpoch: "11111111111111111111111111111111", toast: fresh }));
    expect(h.card()).not.toBeNull();
  });

  it("补充拉取仍为空：不再继续拉取", async () => {
    const h = await hostWithFirstReportInFlight();
    await h.step(0, () => h.backend.answers[0].resolve({ result: "stale_state", toast: null }));
    await h.step(0, () => h.backend.emit(freshSession(h.first, h.clock.now())));
    await h.step(0, () => h.backend.pulls[0].resolve({ surfaceEpoch: "11111111111111111111111111111111", toast: null }));
    await h.step(0, () => h.backend.pulls[1].resolve({ surfaceEpoch: "11111111111111111111111111111111", toast: null }));
    await h.step(LIFETIME_MS);
    expect(h.backend.pulls).toHaveLength(2);
    expect(h.card()).toBeNull();
  });

  it("对账期间没有跨会话推送：空补拉后不额外拉取", async () => {
    const h = await hostWithFirstReportInFlight();
    await h.step(0, () => h.backend.answers[0].resolve({ result: "stale_state", toast: null }));
    await h.step(0, () => h.backend.pulls[0].resolve({ surfaceEpoch: "11111111111111111111111111111111", toast: null }));
    expect(h.backend.pulls).toHaveLength(1);
  });
});
