import { expect, it } from "vitest";
import { MockAutoFitBackend, sampleToast } from "../ipc/m3a-auto-fit-mock";
import type { AutoFitToastSnapshot } from "../ipc/m3a-auto-fit-shapes";
import { AutoFitToastController } from "./toast-controller";
import { ManualClock } from "./test-clock";

const T = 1760000001000;
const E = "11111111111111111111111111111111";

it("late failure of accepted A is retained while B stays current", async () => {
  const clock = new ManualClock(T + 1000);
  const backend = new MockAutoFitBackend({ nowMs: clock.now, schedule: null });
  const base = backend.toastClient();
  let push!: (snapshot: AutoFitToastSnapshot) => void;
  const a = sampleToast();
  const b = { ...a, toastId: "toast-2", toastSeq: 2, undoToken: "undo-token-toast-2" };
  const client = { ...base, onToastChanged: async (handler: typeof push) => { push = handler; return () => {}; }, getToastState: async () => ({ toast: a, surfaceEpoch: E }) };
  const controller = new AutoFitToastController({ client, now: clock.now, setTimer: clock.setTimer, onError: () => {} });
  await controller.start();
  push({ ...a, phase: "consumed", revision: 2 });
  push(b);
  push({ ...a, phase: "undo_failed", revision: 3, expiresAtMs: null, failureCategory: "window_closed" });
  expect(controller.view()).toMatchObject({ kind: "shown", toastId: "toast-2" });
  expect(controller.retainedViews()).toMatchObject([{ kind: "failed", toastId: "toast-1" }]);
  controller.dispose();
});

it("late failure push cannot undo a local unconfirmed close", async () => {
  const clock = new ManualClock(T + 1000);
  const backend = new MockAutoFitBackend({ nowMs: clock.now, schedule: null });
  const base = backend.toastClient(); let push!: (snapshot: AutoFitToastSnapshot) => void;
  const a = sampleToast();
  const b = { ...a, toastId: "toast-2", toastSeq: 2, undoToken: "undo-token-toast-2" };
  const client = { ...base, onToastChanged: async (handler: typeof push) => { push = handler; return () => {}; },
    getToastState: async () => ({ toast: a, surfaceEpoch: E }), dismissToast: async () => { throw new Error("offline"); } };
  const controller = new AutoFitToastController({ client, now: clock.now, setTimer: clock.setTimer, onError: () => {} });
  await controller.start(); push({ ...a, phase: "consumed", revision: 2 }); push(b);
  const failed = { ...a, phase: "undo_failed" as const, revision: 3, expiresAtMs: null, failureCategory: "window_closed" as const };
  push(failed); controller.dismissRetained("toast-1"); await Promise.resolve(); await Promise.resolve();
  push({ ...failed, revision: 4 });
  expect(controller.retainedViews()).toEqual([]); expect(controller.view()).toMatchObject({ toastId: "toast-2" });
  controller.dispose();
});

it("an accepted undo response can recover A after B even if failure push is lost", async () => {
  const clock = new ManualClock(T + 1000);
  const backend = new MockAutoFitBackend({ nowMs: clock.now, schedule: null });
  const base = backend.toastClient(); let push!: (snapshot: AutoFitToastSnapshot) => void;
  let resolve!: (value: Awaited<ReturnType<typeof base.undoToast>>) => void;
  const a = sampleToast();
  const b = { ...a, toastId: "toast-2", toastSeq: 2, undoToken: "undo-token-toast-2" };
  const client = { ...base, onToastChanged: async (handler: typeof push) => { push = handler; return () => {}; },
    getToastState: async () => ({ toast: a, surfaceEpoch: E }),
    undoToast: () => new Promise<Awaited<ReturnType<typeof base.undoToast>>>(done => { resolve = done; }) };
  const controller = new AutoFitToastController({ client, now: clock.now, setTimer: clock.setTimer, onError: () => {} });
  await controller.start(); controller.clickUndo(); push(b);
  resolve({ result: "undo_failed_retry_required", toast: { ...a, phase: "undo_failed", revision: 3, expiresAtMs: null, failureCategory: "window_closed" } });
  await Promise.resolve(); await Promise.resolve();
  expect(controller.view()).toMatchObject({ kind: "shown", toastId: "toast-2" });
  expect(controller.retainedViews()).toMatchObject([{ kind: "failed", toastId: "toast-1" }]);
  controller.dispose();
});

it("closed A followed by B cannot be revived by a late failure push", async () => {
  const clock = new ManualClock(T + 1000);
  const backend = new MockAutoFitBackend({ nowMs: clock.now, schedule: null });
  const base = backend.toastClient(); let push!: (snapshot: AutoFitToastSnapshot) => void;
  const a = sampleToast();
  const b = { ...a, toastId: "toast-2", toastSeq: 2, undoToken: "undo-token-toast-2" };
  const client = { ...base, onToastChanged: async (handler: typeof push) => { push = handler; return () => {}; }, getToastState: async () => ({ toast: a, surfaceEpoch: E }) };
  const controller = new AutoFitToastController({ client, now: clock.now, setTimer: clock.setTimer, onError: () => {} });
  await controller.start(); push({ ...a, phase: "consumed", revision: 2 });
  push({ ...a, phase: "closed", revision: 4 }); push(b);
  push({ ...a, phase: "undo_failed", revision: 3, expiresAtMs: null, failureCategory: "window_closed" });
  expect(controller.retainedViews()).toEqual([]); expect(controller.view()).toMatchObject({ toastId: "toast-2" });
  controller.dispose();
});
