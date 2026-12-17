// 生产提示控制器直接消费共享场景（PR #180 审查补充）：用 m3a-auto-fit-v1.json 的
// state_scenarios 驱动 AutoFitToastController 本身（不是测试内参考状态机），
// 逐步对拍与提示窗相关的期望字段。
//
// 映射：推送 / 拉取 / 命令响应由脚本化客户端按 sourceGeneration 投递给当时的控制器；
// subscribeFresh = 提示窗重新加载（释放旧控制器、新建并 start）；tick / timerFire = 推进同一时钟。
// 只属于主窗或参考状态机内部的步骤（开关快照、并发订阅握手、不可用标记、拉取令牌）
// 在提示窗里没有对应物，跳过；只对拍下面列出的提示字段。
import { describe, expect, it } from "vitest";

import type { AutoFitToastClient } from "../ipc/m3a-auto-fit-client";
import { fixture } from "../ipc/m3a-auto-fit-mirror";
import {
  parseAutoFitToastSnapshot,
  parseOpenMainForUndoResponse,
  parseSetAutoFitToastHoldResponse,
  parseUndoAutoFitToastResponse,
  type AutoFitToastSnapshot,
} from "../ipc/m3a-auto-fit-shapes";
import { recordOf } from "../ipc/primitives";
import { ManualClock, flush } from "./test-clock";
import { AutoFitToastController } from "./toast-controller";

const TOAST_KEYS = [
  "promptVisible",
  "toastId",
  "toastSeq",
  "toastPhase",
  "toastRevision",
  "held",
  "expiresAtMs",
  "failureCategory",
  "fittedSize",
  "affectedCount",
  "pendingUndoToastId",
  "pendingOpenMainToastId",
  "pendingHoverAction",
] as const;

/**
 * 场景期望里不对拍的字段及原因。测试会核对这份清单与样例里实际出现的字段完全一致，
 * 样例新增字段时必须在这里或 TOAST_KEYS 里明确归类。
 */
const NOT_COMPARED: Record<string, string> = {
  // 主窗的开关状态与其会话：提示窗不订阅开关状态。
  autoFitAvailable: "主窗开关状态",
  autoFitDisplay: "主窗开关状态",
  autoFitStateVersion: "主窗开关状态",
  effectiveEnabled: "主窗开关状态",
  paused: "主窗开关状态",
  switchEnabled: "主窗开关状态",
  sessionId: "主窗开关快照的会话号（提示会话由 toastSeq 等字段间接核对）",
  droppedDuplicateAutoFitPush: "主窗开关推送的丢弃计数",
  droppedOldSubAutoFitPush: "主窗开关推送的丢弃计数",
  droppedStaleAutoFitPull: "主窗开关拉取的丢弃计数",
  droppedStaleAutoFitPush: "主窗开关推送的丢弃计数",
  droppedWhileUnavailable: "主窗“不可用”降级的丢弃计数",
  // 参考状态机内部的订阅簿记：生产提示窗每个控制器只订阅一次，换代即新建控制器。
  begunGeneration: "参考状态机的订阅代号",
  generation: "参考状态机的订阅代号",
  closedStaleListeners: "参考状态机的并发订阅簿记",
  liveListenerGenerations: "参考状态机的并发订阅簿记",
  pushAdvancedDuringSync: "参考状态机的内部标志；效果由下一步的 toast 字段核对",
  // 参考状态机的审计计数：生产不计数，丢弃与忽略的效果由同一步的 toast 字段（未被改动）核对。
  droppedDuplicateToastPush: "参考审计计数",
  droppedOldSubPull: "参考审计计数",
  droppedOldSubToastPush: "参考审计计数",
  droppedStaleToastPull: "参考审计计数",
  droppedStaleToastPush: "参考审计计数",
  droppedStaleToastResponseSnapshot: "参考审计计数",
  droppedStaleUndoResponse: "参考审计计数",
  droppedTerminalResurrect: "参考审计计数",
  droppedWrongSessionPush: "参考审计计数",
  preservedToastOnNullResponse: "参考审计计数",
  ignoredClicks: "参考审计计数；生产对应的是没有发出请求，由 pending* 字段与 ALLOWED_UNMATCHED 核对",
  ignoredStaleTimer: "参考审计计数",
  // 最近一次命令结果：生产不保留，结果的效果由 toastPhase / held 等字段核对。
  lastUndoResult: "生产不保留最近一次命令结果",
  lastHoverResult: "生产不保留最近一次命令结果",
  lastOpenMainResult: "生产不保留最近一次命令结果",
};

/**
 * 每个场景里“场景给了响应、生产却没发出对应请求”的次数，逐场景写死；未列出的场景必须为 0。
 * 这些响应按推送投递给生产控制器，检验旧快照不覆盖新状态。
 */
const ALLOWED_UNMATCHED: Record<string, { count: number; reason: string }> = {
  "duplicate-undo-never-reundos": { count: 1, reason: "第二次点撤销被忽略，生产不发请求；样例仍给出后端回执" },
  "prompt-expired-never-undoes": { count: 1, reason: "点已到期的提示被忽略，生产不发请求" },
  "failure-lifecycle-open-main-and-close": { count: 1, reason: "提示已关闭后点打开适窗被忽略，生产不发请求" },
  "open-main-on-shown-rejected": { count: 1, reason: "普通提示上没有打开适窗，生产不发请求" },
  "stale-pulls-and-responses-audit": { count: 1, reason: "旧订阅代的撤销响应：旧控制器已释放" },
  "hover-pause-race-out-of-order-responses": { count: 1, reason: "悬停请求串行，release 合并后少发一条" },
};

/** 提示窗里没有对应物的步骤。 */
const MAIN_ONLY_STEPS = new Set([
  "pullAutoFit",
  "pushAutoFit",
  "beginSubscribe",
  "completeSubscribe",
  "resolveStaleListen",
  "markUnavailable",
  "startToastPull",
]);

/**
 * 不由生产提示控制器对拍的场景及原因（这些规则由参考状态机测试锁定）：
 * 都依赖主窗的开关快照、并发订阅握手或“不可用”降级，提示窗不接收这些输入。
 */
const NOT_TOAST_WINDOW: Record<string, string> = {
  "legacy-unavailable-safe-degrade": "主窗读不到开关状态时的降级；提示窗不订阅开关状态",
  "switch-paused-combinations": "开关与暂停组合只显示在主窗",
  "autofit-session-reset-clears-toast-baseline": "由开关快照换会话清提示基线；提示窗收不到开关快照，换会话由提示拉取完成",
  "concurrent-subscribe-new-listen-first": "主窗并发重订阅握手；提示窗每个控制器只订阅一次",
  "concurrent-subscribe-old-listen-first": "同上",
};

/**
 * 与参考状态机有意不同、逐步列出的字段（其余字段照常对拍）。
 * 生产控制器同一时刻只留一条在途的悬停请求：鼠标在 hold 在途时离开，等 hold 响应回来再发 release，
 * 所以那一步“在途动作”仍是 hold；最终状态（释放、修订号 3、照常显示）与参考一致。
 */
const KEY_DEVIATIONS: Record<string, { step: number; key: string; reason: string }[]> = {
  "hover-pause-race-out-of-order-responses": [
    { step: 4, key: "pendingHoverAction", reason: "悬停请求串行：release 等 hold 响应后再发" },
  ],
};

type Pending<T> = { resolve: (value: T) => void };

class ScriptedGeneration {
  handler: ((toast: AutoFitToastSnapshot) => void) | null = null;
  pulls: Pending<{ toast: AutoFitToastSnapshot | null }>[] = [];
  undos: Pending<unknown>[] = [];
  holds: Pending<unknown>[] = [];
  opens: Pending<unknown>[] = [];

  client(): AutoFitToastClient {
    return {
      getToastState: () => new Promise((resolve) => this.pulls.push({ resolve })),
      undoToast: () => new Promise((resolve) => this.undos.push({ resolve: resolve as (v: unknown) => void })),
      setToastHold: () => new Promise((resolve) => this.holds.push({ resolve: resolve as (v: unknown) => void })),
      openMainForUndo: () => new Promise((resolve) => this.opens.push({ resolve: resolve as (v: unknown) => void })),
      reportToastSurfaceEmpty: () => Promise.reject(new Error("unused")),
      onToastChanged: (handler) => {
        this.handler = handler;
        return Promise.resolve(() => {
          this.handler = null;
        });
      },
    };
  }
}

class Runner {
  readonly clock = new ManualClock(0);
  private generations = new Map<number, ScriptedGeneration>();
  private generation = 0;
  controller: AutoFitToastController | null = null;
  /** 场景里的命令响应在生产里没有对应请求（生产没发出该请求）的次数。 */
  unmatchedResponses = 0;

  private gen(step: Record<string, unknown>): ScriptedGeneration | undefined {
    return this.generations.get(step.sourceGeneration as number);
  }

  async step(step: Record<string, unknown>): Promise<void> {
    const kind = step.kind as string;
    if (typeof step.nowMs === "number" && step.nowMs > this.clock.nowMs) {
      this.clock.advance(step.nowMs - this.clock.nowMs);
    }
    if (kind === "timerFire" && typeof step.expiresAtMs === "number" && step.expiresAtMs > this.clock.nowMs) {
      // 参考里的 timerFire 是“绑定 (toastId, revision, expiresAtMs) 的定时器触发”；生产定时器挂在同一个时钟上，
      // 推进到它的截止点让它真正触发。旧轮的定时器截止点早已过去，这里不推进，由控制器自己忽略。
      this.clock.advance(step.expiresAtMs - this.clock.nowMs);
    }
    if (kind === "subscribeFresh") {
      this.controller?.dispose();
      this.generation += 1;
      const generation = new ScriptedGeneration();
      this.generations.set(this.generation, generation);
      this.controller = new AutoFitToastController({
        client: generation.client(),
        now: this.clock.now,
        setTimer: this.clock.setTimer,
        onError: () => undefined,
      });
      void this.controller.start();
    } else if (kind === "pushToast") {
      this.gen(step)?.handler?.(parseAutoFitToastSnapshot(step.snapshot));
    } else if (kind === "pullToast") {
      const pending = this.gen(step)?.pulls.shift();
      const snapshot = step.snapshot === null ? null : parseAutoFitToastSnapshot(step.snapshot);
      if (pending !== undefined) {
        pending.resolve({ toast: snapshot });
      } else if (step.sourceGeneration === this.generation) {
        // 场景里同一订阅的第二次拉取：生产提示窗不会自发重拉，按“已发出的拉取迟到”处理。
        this.controller?.applyPull(snapshot);
      }
    } else if (kind === "clickUndo") {
      this.controller?.clickUndo();
    } else if (kind === "clickOpenMain") {
      this.controller?.clickOpenMain();
    } else if (kind === "mouseEnter") {
      this.controller?.pointerEnter();
    } else if (kind === "mouseLeave") {
      this.controller?.pointerLeave();
    } else if (kind === "undoResponse" || kind === "hoverResponse" || kind === "openMainResponse") {
      const generation = this.gen(step);
      const queue =
        kind === "undoResponse" ? generation?.undos : kind === "hoverResponse" ? generation?.holds : generation?.opens;
      const parse =
        kind === "undoResponse"
          ? parseUndoAutoFitToastResponse
          : kind === "hoverResponse"
            ? parseSetAutoFitToastHoldResponse
            : parseOpenMainForUndoResponse;
      const pending = queue?.shift();
      if (pending === undefined) {
        // 生产没发这条请求（例如点了已到期的提示、悬停请求已合并）。响应里的快照是后端当时的权威状态，
        // 后端同样会推送它，按推送投递，检验迟到旧快照不会盖掉新状态。
        this.unmatchedResponses += 1;
        const toast = recordOf(step.response, "response").toast;
        if (toast !== null && toast !== undefined) {
          generation?.handler?.(parseAutoFitToastSnapshot(toast));
        }
      } else {
        pending.resolve(parse(step.response));
      }
    } else if (kind !== "tick" && kind !== "timerFire" && !MAIN_ONLY_STEPS.has(kind)) {
      throw new Error(`未映射的步骤：${kind}`);
    }
    await flush();
  }

  view(): Record<string, unknown> {
    const controller = this.controller;
    if (controller === null) {
      return {};
    }
    const { toast, pendingUndoToastId, pendingOpenMainToastId, pendingHoverAction } = controller.inspect();
    const view = controller.view();
    return {
      promptVisible: view.kind === "failed" || (view.kind === "shown" && toast?.phase === "shown"),
      toastId: toast?.toastId ?? null,
      toastSeq: toast?.toastSeq ?? null,
      toastPhase: toast?.phase ?? null,
      toastRevision: toast?.revision ?? null,
      held: toast?.held ?? null,
      expiresAtMs: toast?.expiresAtMs ?? null,
      failureCategory: toast?.failureCategory ?? null,
      fittedSize: toast?.fittedSize ?? null,
      affectedCount: toast?.affectedCount ?? null,
      pendingUndoToastId,
      pendingOpenMainToastId,
      pendingHoverAction,
    };
  }
}

const toastScenarios = fixture.state_scenarios.filter((scenario) => !(scenario.name in NOT_TOAST_WINDOW));

describe("生产提示控制器 × 共享状态场景", () => {
  it("排除清单只含样例里真实存在的场景", () => {
    const names = new Set(fixture.state_scenarios.map((scenario) => scenario.name));
    for (const name of Object.keys(NOT_TOAST_WINDOW)) {
      expect(names.has(name), name).toBe(true);
    }
    for (const name of [...Object.keys(KEY_DEVIATIONS), ...Object.keys(ALLOWED_UNMATCHED)]) {
      expect(names.has(name), name).toBe(true);
    }
    // #214 用 2 条按新算术移植的场景替换了 5 条旧悬停场景。
    expect(toastScenarios.length).toBeGreaterThanOrEqual(18);
  });

  it("样例期望里的每个字段都已归类：要么对拍，要么在不对拍清单里写明原因", () => {
    const seen = new Set<string>();
    for (const scenario of fixture.state_scenarios) {
      for (const raw of scenario.steps) {
        const step = recordOf(raw, "step");
        if (step.expect !== undefined) {
          for (const key of Object.keys(recordOf(step.expect, "step.expect"))) {
            seen.add(key);
          }
        }
      }
    }
    const compared = new Set<string>(TOAST_KEYS);
    const unclassified = [...seen].filter((key) => !compared.has(key) && !(key in NOT_COMPARED));
    expect(unclassified).toEqual([]);
    const notInFixture = Object.keys(NOT_COMPARED).filter((key) => !seen.has(key));
    expect(notInFixture).toEqual([]);
  });

  it.each(toastScenarios.map((scenario) => [scenario.name, scenario] as const))("%s", async (_name, scenario) => {
    const runner = new Runner();
    for (const [index, raw] of scenario.steps.entries()) {
      const step = recordOf(raw, "step");
      await runner.step(step);
      if (step.expect === undefined) {
        continue;
      }
      const expected = recordOf(step.expect, "step.expect");
      const actual = runner.view();
      const skipped = new Set(
        (KEY_DEVIATIONS[scenario.name] ?? []).filter((d) => d.step === index).map((d) => d.key),
      );
      for (const key of TOAST_KEYS) {
        if (key in expected && !skipped.has(key)) {
          expect(actual[key], `步骤 ${index}（${String(step.kind)}）的 ${key}`).toEqual(expected[key]);
        }
      }
    }
    expect(runner.unmatchedResponses, "未配对响应数").toBe(ALLOWED_UNMATCHED[scenario.name]?.count ?? 0);
  });
});
