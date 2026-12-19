// #214 增补契约（m3a-toast-hover-v1.json）：悬停暂停、逐卡关闭与提示面租约。
// 校验器逐条对拍合法与不合法样例；暂停算术同时对拍前端本地时间线与模拟后端；
// 关闭命令对拍模拟后端；续租判定对拍参考写法；倒计时显示对拍 toastCountdown。
import { describe, expect, it } from "vitest";

import { holdTimeline, releaseTimeline, toastCountdown } from "../auto-fit/toast-timeline";
import { ManualClock } from "../auto-fit/test-clock";
import { fixture, hoverFixture, rawFixture } from "./m3a-auto-fit-mirror";
import { decideLease, MockAutoFitBackend } from "./m3a-auto-fit-mock";
import {
  AUTO_FIT_HOLD_PAUSE_CAP_MS,
  DISMISS_AUTO_FIT_TOAST_RESULTS,
  RENEW_TOAST_SURFACE_LEASE_RESULTS,
  TOAST_SURFACE_LEASE_GRACE_MS,
  TOAST_SURFACE_LEASE_INTERVAL_MAX_MS,
  parseAutoFitToastSnapshot,
  parseGetAutoFitToastStateResponse,
  parseDismissAutoFitToastRequest,
  parseDismissAutoFitToastResponse,
  parseRenewToastSurfaceLeaseRequest,
  parseRenewToastSurfaceLeaseResponse,
  parseReportToastSurfaceEmptyRequest,
  parseReportToastSurfaceEmptyResponse,
  parseSetAutoFitToastHoldRequest,
  parseSetAutoFitToastHoldResponse,
  type AutoFitToastSnapshot,
} from "./m3a-auto-fit-shapes";

const parsers: Record<string, (value: unknown) => unknown> = {
  autoFitToastSnapshot: parseAutoFitToastSnapshot,
  setAutoFitToastHoldResponse: parseSetAutoFitToastHoldResponse,
  dismissAutoFitToastRequest: parseDismissAutoFitToastRequest,
  dismissAutoFitToastResponse: parseDismissAutoFitToastResponse,
  renewToastSurfaceLeaseRequest: parseRenewToastSurfaceLeaseRequest,
  renewToastSurfaceLeaseResponse: parseRenewToastSurfaceLeaseResponse,
  reportToastSurfaceEmptyResponse: parseReportToastSurfaceEmptyResponse,
};

function snapshot(value: unknown): AutoFitToastSnapshot {
  return parseAutoFitToastSnapshot(value);
}

function backendAt(nowMs: number, initialToast: AutoFitToastSnapshot | null): MockAutoFitBackend {
  const clock = new ManualClock(nowMs);
  return new MockAutoFitBackend({ nowMs: clock.now, schedule: null, initialToast });
}

describe("#214 增补契约样例", () => {
  it("样例头与常量和前端一致", () => {
    expect(hoverFixture.contract_version).toBe(rawFixture.contract_version);
    expect(hoverFixture.extends).toBe("m3a-auto-fit-v1.json");
    expect(hoverFixture.constants).toEqual({
      holdPauseCapMs: AUTO_FIT_HOLD_PAUSE_CAP_MS,
      leaseGraceMs: TOAST_SURFACE_LEASE_GRACE_MS,
      leaseIntervalMaxMs: TOAST_SURFACE_LEASE_INTERVAL_MAX_MS,
      legacyFallbackFloorMs: 65000,
    });
    expect(hoverFixture.enums.dismissAutoFitToastResult).toEqual([...DISMISS_AUTO_FIT_TOAST_RESULTS]);
    expect(hoverFixture.enums.renewToastSurfaceLeaseResult).toEqual([...RENEW_TOAST_SURFACE_LEASE_RESULTS]);
  });

  it("被取代的旧样例都真实存在，接线后已从基础样例里去掉", () => {
    const gone = hoverFixture.supersedes;
    const rawNames = new Set(rawFixture.invalid_samples.map((sample) => sample.name));
    const rawScenarios = new Set(rawFixture.state_scenarios.map((scenario) => scenario.name));
    for (const name of gone.invalid_samples) {
      expect(rawNames.has(name), name).toBe(true);
      expect(fixture.invalid_samples.some((sample) => sample.name === name), name).toBe(false);
    }
    for (const name of gone.state_scenarios) {
      expect(rawScenarios.has(name), name).toBe(true);
      expect(fixture.state_scenarios.some((scenario) => scenario.name === name), name).toBe(false);
    }
    for (const key of gone.command_variants) {
      const [command, variant] = key.split(".");
      expect(rawFixture.command_variants[command]?.[variant], key).toBeDefined();
      expect(fixture.command_variants[command]?.[variant], key).toBeUndefined();
    }
    expect(fixture.commands.set_auto_fit_toast_hold).toEqual(hoverFixture.commands.set_auto_fit_toast_hold);
  });

  it("三条命令的样例请求与响应都过校验器", () => {
    const { set_auto_fit_toast_hold: hold, dismiss_auto_fit_toast: dismiss, renew_toast_surface_lease: lease } =
      hoverFixture.commands;
    expect(parseSetAutoFitToastHoldRequest(hold.request)).toEqual(hold.request);
    expect(parseSetAutoFitToastHoldResponse(hold.response)).toEqual(hold.response);
    expect(parseDismissAutoFitToastRequest(dismiss.request)).toEqual(dismiss.request);
    expect(parseDismissAutoFitToastResponse(dismiss.response)).toEqual(dismiss.response);
    expect(parseRenewToastSurfaceLeaseRequest(lease.request)).toEqual(lease.request);
    expect(parseRenewToastSurfaceLeaseResponse(lease.response)).toEqual(lease.response);
  });

  it("合法快照与响应原样通过（含超过旧 60 秒上限的截止）", () => {
    for (const [name, value] of Object.entries(hoverFixture.valid_snapshots)) {
      expect(parseAutoFitToastSnapshot(value), name).toEqual(value);
    }
    for (const sample of hoverFixture.valid_responses) {
      const parse = parsers[sample.kind];
      expect(parse, sample.name).toBeTruthy();
      expect(parse?.(sample.value), sample.name).toEqual(sample.value);
    }
  });

  it("不合形状样例全部被拒绝", () => {
    expect(hoverFixture.invalid_samples.length).toBeGreaterThanOrEqual(39);
    for (const sample of hoverFixture.invalid_samples) {
      const parse = parsers[sample.kind];
      expect(parse, sample.name).toBeTruthy();
      expect(() => parse?.(sample.value), sample.name).toThrow();
    }
  });

  it("授权：两条新命令只许提示窗调用", () => {
    const labels = ["auto-fit-toast", "main", "group-tab", "other-view"];
    const actions = ["command:dismiss_auto_fit_toast", "command:renew_toast_surface_lease"];
    expect(hoverFixture.authorization.authorizedCallerLabelsByAction).toEqual(
      Object.fromEntries(actions.map((action) => [action, ["auto-fit-toast"]])),
    );
    const seen = hoverFixture.authorization.cases.map((item) => `${item.callerLabel}|${item.action}`);
    expect(new Set(seen)).toEqual(new Set(actions.flatMap((action) => labels.map((label) => `${label}|${action}`))));
    for (const item of hoverFixture.authorization.cases) {
      expect(item.allowed, `${item.callerLabel}|${item.action}`).toBe(item.callerLabel === "auto-fit-toast");
    }
  });
});

describe("#214 暂停算术（hold_cases）", () => {
  for (const testCase of hoverFixture.hold_cases) {
    it(`前端本地时间线：${testCase.name}`, () => {
      const before = snapshot(testCase.before);
      const after = snapshot(testCase.after);
      const timeline = { expiresAtMs: before.expiresAtMs ?? 0, hold: before.hold ?? null };
      const step =
        testCase.action === "hold"
          ? holdTimeline(timeline, testCase.nowMs)
          : releaseTimeline(timeline, testCase.nowMs);
      expect(step.kind).toBe(testCase.result);
      expect(step.timeline.expiresAtMs).toBe(after.expiresAtMs);
      if (after.phase === "shown") {
        expect(step.timeline.hold).toEqual(after.hold ?? null);
      }
    });

    it(`模拟后端：${testCase.name}`, async () => {
      const before = snapshot(testCase.before);
      const backend = backendAt(testCase.nowMs, before);
      const response = await backend.toastClient().setToastHold({
        sessionId: before.sessionId,
        toastId: before.toastId,
        undoToken: before.undoToken,
        expectedRevision: before.revision,
        action: testCase.action,
      });
      expect(parseSetAutoFitToastHoldResponse(response)).toEqual(response);
      expect(response).toEqual({ result: testCase.result, toast: testCase.after });
    });
  }
});

describe("#214 逐卡关闭（dismiss_cases，对拍模拟后端）", () => {
  for (const testCase of hoverFixture.dismiss_cases) {
    it(testCase.name, async () => {
      const before = testCase.before === null ? null : snapshot(testCase.before);
      const backend = backendAt(testCase.nowMs, before);
      const request = parseDismissAutoFitToastRequest(testCase.request);
      const dismiss = backend.toastClient().dismissToast;
      expect(dismiss).toBeDefined();
      const response = await dismiss!(request);
      expect(parseDismissAutoFitToastResponse(response)).toEqual(response);
      expect(response).toEqual(testCase.response);
    });
  }

  it("关掉的失败卡不再挡住空面隐藏，主窗撤销记录仍在", async () => {
    const clock = new ManualClock(1760000003000);
    const backend = new MockAutoFitBackend({ nowMs: clock.now, schedule: null });
    const client = backend.toastClient();
    backend.setNextUndoOutcome("window_closed");
    const failed = (
      await client.undoToast({ sessionId: "session-1", toastId: "toast-1", undoToken: "undo-token-toast-1", expectedRevision: 1 })
    ).toast!;
    expect(failed.phase).toBe("undo_failed");
    const dismissed = await client.dismissToast!({
      sessionId: failed.sessionId,
      toastId: failed.toastId,
      undoToken: failed.undoToken,
      expectedRevision: failed.revision,
    });
    expect(dismissed).toMatchObject({ result: "dismissed", toast: { phase: "undo_failed", dismissed: true } });
    expect((await backend.undoActions().getUndoState()).phase).toBe("retry_required");
    const report = await client.reportToastSurfaceEmpty({
      surfaceEpoch: "11111111111111111111111111111111",
      sessionId: "session-1",
      lastToastSeq: 1,
      lastRevision: dismissed.toast!.revision,
    });
    expect(report.result).toBe("hidden");
    // 主窗重试再失败：仍保持关闭标记，不会重新弹出。
    await backend.undoActions().retryUndo();
    await Promise.resolve();
    const latest = (await client.getToastState()).toast;
    expect(latest).toMatchObject({ phase: "undo_failed", dismissed: true });
  });
});

describe("#214 提示面租约（lease_cases）", () => {
  for (const testCase of hoverFixture.lease_cases) {
    it(testCase.name, () => {
      const state = { sessionId: "session-1", surfaceEpoch: "11111111111111111111111111111111", ...testCase.state };
      if (testCase.request === null) {
        // 前端不再续租：截止一到兜底照常隐藏空白提示窗。
        expect(testCase.fallbackFires).toBe(true);
        expect(state.fallbackDeadlineMs).not.toBeNull();
        expect(testCase.nowMs).toBeGreaterThanOrEqual(state.fallbackDeadlineMs ?? Infinity);
        return;
      }
      const decision = decideLease(state, parseRenewToastSurfaceLeaseRequest(testCase.request), testCase.nowMs);
      expect(decision.result).toBe(testCase.result);
      expect(decision.fallbackDeadlineMs).toBe(testCase.fallbackDeadlineAfterMs);
    });
  }
});

describe("#214 倒计时显示（display_cases）", () => {
  for (const testCase of hoverFixture.display_cases) {
    it(testCase.name, () => {
      const value = snapshot(testCase.snapshot);
      const countdown = toastCountdown(
        { expiresAtMs: value.expiresAtMs, hold: value.hold ?? null, lifetimeMs: value.lifetimeMs },
        testCase.nowMs,
      );
      expect(countdown.remainingMs).toBe(testCase.expect.remainingMs);
      expect(countdown.frozen).toBe(testCase.expect.frozen);
      if (testCase.expect.barFraction === null) {
        expect(countdown.barFraction).toBeNull();
      } else {
        expect(countdown.barFraction).toBeCloseTo(testCase.expect.barFraction, 10);
      }
    });
  }
});

it("#214 空面报告代次样例逐条校验", () => {
  const cases = hoverFixture.surface_epoch_empty_cases;
  for (const item of cases) {
    const request = { sessionId: "session-1", lastToastSeq: 1, lastRevision: 2, ...("surfaceEpoch" in item ? {surfaceEpoch:item.surfaceEpoch} : {}) };
    if (item.result === "invalid_argument") expect(() => parseReportToastSurfaceEmptyRequest(request)).toThrow();
    else expect(parseReportToastSurfaceEmptyRequest(request)).toEqual(request);
  }
});


it("#214 重连摘要样例与续租代次对拍", () => {
  for (const item of hoverFixture.reconnect_cases) {
    if (!("response" in item) || item.response === undefined) continue;
    expect(parseGetAutoFitToastStateResponse(item.response)).toEqual(item.response);
  }
  for (const item of hoverFixture.surface_epoch_lease_cases) {
    if (item.result === "invalid_argument") expect(() => parseRenewToastSurfaceLeaseRequest(item.request)).toThrow();
    else expect(parseRenewToastSurfaceLeaseRequest(item.request)).toEqual(item.request);
  }
});
