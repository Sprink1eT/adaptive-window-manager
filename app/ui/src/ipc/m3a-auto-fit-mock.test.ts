// 模拟后端与共享样例对齐（#171）：默认输出逐字等于 m3a-auto-fit-v1.json 的命令响应，
// 演示页与组件测试里看到的数据就是契约样例，不另造一套。
import { describe, expect, it } from "vitest";

import { ManualClock, flush } from "../auto-fit/test-clock";
import { fixture } from "./m3a-auto-fit-mirror";
import { MockAutoFitBackend, sampleToast } from "./m3a-auto-fit-mock";
import {
  parseAutoFitToastSnapshot,
  parseOpenMainForUndoRequest,
  parseReportToastSurfaceEmptyRequest,
  parseSetAutoFitToastHoldRequest,
  parseUndoAutoFitToastRequest,
} from "./m3a-auto-fit-shapes";

function backendAt(clock: ManualClock): MockAutoFitBackend {
  return new MockAutoFitBackend({ nowMs: clock.now, schedule: null });
}

describe("模拟后端与共享样例", () => {
  it("get_auto_fit_state / get_auto_fit_toast_state 与样例一致", async () => {
    const backend = backendAt(new ManualClock(1760000002000));
    expect(await backend.mainClient().getAutoFitState()).toEqual(fixture.commands.get_auto_fit_state.response);
    expect(await backend.toastClient().getToastState()).toEqual({ ...(fixture.commands.get_auto_fit_toast_state.response as Record<string, unknown>), surfaceEpoch: "11111111111111111111111111111111", retainedFailures: [] });
  });

  it("undo_auto_fit_toast 与样例一致", async () => {
    const backend = backendAt(new ManualClock(1760000002000));
    const command = fixture.commands.undo_auto_fit_toast;
    expect(await backend.toastClient().undoToast(parseUndoAutoFitToastRequest(command.request))).toEqual(command.response);
  });

  it("set_auto_fit_toast_hold 与样例一致", async () => {
    // #214：新样例的提示签发时带 lifetimeMs，悬停发生在签发后 2 秒。
    const clock = new ManualClock(1760000003000);
    const backend = new MockAutoFitBackend({
      nowMs: clock.now,
      schedule: null,
      initialToast: { ...sampleToast(), lifetimeMs: 10000 },
    });
    const command = fixture.commands.set_auto_fit_toast_hold;
    expect(await backend.toastClient().setToastHold(parseSetAutoFitToastHoldRequest(command.request))).toEqual(command.response);
  });

  it("撤销失败（unknown）后 open_main_for_undo 与样例一致", async () => {
    const backend = backendAt(new ManualClock(1760000003000));
    backend.setNextUndoOutcome("unknown");
    await backend.toastClient().undoToast(parseUndoAutoFitToastRequest(fixture.commands.undo_auto_fit_toast.request));
    let opened = 0;
    backend.onOpenMain(() => {
      opened += 1;
    });
    const command = fixture.commands.open_main_for_undo;
    expect(await backend.toastClient().openMainForUndo(parseOpenMainForUndoRequest(command.request))).toEqual(command.response);
    expect(opened).toBe(1);
  });

  it("report_toast_surface_empty 与样例一致：水位对齐、到期先推进为 expired 再回 hidden", async () => {
    const backend = backendAt(new ManualClock(1760000011000));
    const command = fixture.commands.report_toast_surface_empty;
    expect(
      await backend.toastClient().reportToastSurfaceEmpty(parseReportToastSurfaceEmptyRequest({ ...(command.request as Record<string, unknown>), surfaceEpoch: "11111111111111111111111111111111" })),
    ).toEqual(command.response);
    expect(backend.surfaceHiddenCount).toBe(1);
  });

  it("report_toast_surface_empty 的各结果变体与样例一致", async () => {
    const variants = fixture.command_variants.report_toast_surface_empty;
    const report = (backend: MockAutoFitBackend, lastToastSeq: number, lastRevision: number, sessionId = "session-1") =>
      backend.toastClient().reportToastSurfaceEmpty({ surfaceEpoch: "11111111111111111111111111111111", sessionId, lastToastSeq, lastRevision });

    // 未到期：still_active，不隐藏。
    const early = backendAt(new ManualClock(1760000002000));
    expect(await report(early, 1, 1)).toEqual(variants.still_active_shown);
    // 水位不符：stale_state 回带当前快照；会话不合：stale_state 且无快照。
    expect(await report(early, 1, 2)).toEqual(variants.stale_state_shown);
    expect(await report(early, 1, 1, "session-other")).toEqual(variants.stale_state_no_toast);
    expect(early.surfaceHiddenCount).toBe(0);

    // 已撤销（consumed）：hidden。
    const consumed = backendAt(new ManualClock(1760000002000));
    await consumed.toastClient().undoToast(parseUndoAutoFitToastRequest(fixture.commands.undo_auto_fit_toast.request));
    expect(await report(consumed, 1, 2)).toEqual(variants.hidden_consumed);

    // 撤销失败保留态：still_active。
    const failed = backendAt(new ManualClock(1760000003000));
    failed.setNextUndoOutcome("unknown");
    await failed.toastClient().undoToast(parseUndoAutoFitToastRequest(fixture.commands.undo_auto_fit_toast.request));
    const failedToast = (await failed.toastClient().getToastState()).toast!;
    expect(await report(failed, 1, failedToast.revision)).toEqual(variants.still_active_undo_failed);

    // 本会话从未签发提示：(0,0) 水位 hidden 且无快照。
    const empty = new MockAutoFitBackend({ nowMs: () => 1760000002000, schedule: null, initialToast: null });
    expect(await report(empty, 0, 0)).toEqual(variants.hidden_no_toast);
    expect(empty.surfaceHiddenCount).toBe(1);
  });

  it("推送的每一份提示快照都通过契约校验（不含禁用字段）", async () => {
    const clock = new ManualClock(1760000002000);
    const backend = backendAt(clock);
    const pushed: unknown[] = [];
    await backend.toastClient().onToastChanged((toast) => pushed.push(toast));
    backend.fitNewWindow({ width: 1280, height: 900 });
    const current = (await backend.toastClient().getToastState()).toast!;
    await backend.toastClient().setToastHold({ ...current, expectedRevision: current.revision, action: "hold" });
    backend.setNextUndoOutcome("window_closed");
    const held = (await backend.toastClient().getToastState()).toast!;
    await backend.toastClient().undoToast({ ...held, expectedRevision: held.revision });
    await backend.undoActions().abandonUndo();
    await flush();
    expect(pushed.length).toBeGreaterThanOrEqual(5);
    for (const toast of pushed) {
      expect(() => parseAutoFitToastSnapshot(toast)).not.toThrow();
    }
  });
});
