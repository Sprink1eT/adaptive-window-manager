// 模拟后端与共享样例对齐（#171）：默认输出逐字等于 m3a-auto-fit-v1.json 的命令响应，
// 演示页与组件测试里看到的数据就是契约样例，不另造一套。
import { describe, expect, it } from "vitest";

import { ManualClock, flush } from "../auto-fit/test-clock";
import { fixture } from "./m3a-auto-fit-mirror";
import { MockAutoFitBackend } from "./m3a-auto-fit-mock";
import {
  parseAutoFitToastSnapshot,
  parseOpenMainForUndoRequest,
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
    expect(await backend.toastClient().getToastState()).toEqual(fixture.commands.get_auto_fit_toast_state.response);
  });

  it("undo_auto_fit_toast 与样例一致", async () => {
    const backend = backendAt(new ManualClock(1760000002000));
    const command = fixture.commands.undo_auto_fit_toast;
    expect(await backend.toastClient().undoToast(parseUndoAutoFitToastRequest(command.request))).toEqual(command.response);
  });

  it("set_auto_fit_toast_hold 与样例一致", async () => {
    const backend = backendAt(new ManualClock(1760000002000));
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
