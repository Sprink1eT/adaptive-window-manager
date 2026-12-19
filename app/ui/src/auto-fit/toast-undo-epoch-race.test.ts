import { expect, it } from "vitest";
import { MockAutoFitBackend, sampleToast } from "../ipc/m3a-auto-fit-mock";
import { AutoFitToastController } from "./toast-controller";
import { ManualClock, flush } from "./test-clock";
const T = 1760000001000, E = "11111111111111111111111111111111";
for (const outcome of ["success", "error"] as const) it(`settles initial epoch undo ${outcome}`, async () => {
  const clock = new ManualClock(T + 1000), backend = new MockAutoFitBackend({ nowMs: clock.now, schedule: null }), base = backend.toastClient();
  let push!: (s: ReturnType<typeof sampleToast>) => void;
  let finishPull!: (v: Awaited<ReturnType<typeof base.getToastState>>) => void;
  let finishUndo!: (v: Awaited<ReturnType<typeof base.undoToast>>) => void;
  let failUndo!: (e: unknown) => void; let calls = 0;
  const toast = sampleToast();
  const client = { ...base, onToastChanged: async (h: typeof push) => { push = h; return () => {}; },
    getToastState: () => new Promise<Awaited<ReturnType<typeof base.getToastState>>>(r => { finishPull = r; }),
    undoToast: () => { calls++; return new Promise<Awaited<ReturnType<typeof base.undoToast>>>((r, j) => { finishUndo = r; failUndo = j; }); } };
  const c = new AutoFitToastController({ client, now: clock.now, setTimer: clock.setTimer, onError: () => {} });
  const start = c.start(); await flush(); push(toast); c.clickUndo(); finishPull({ toast, surfaceEpoch: E }); await start;
  if (outcome === "success") { const consumed = { ...toast, phase: "consumed" as const, revision: 2 }; push(consumed); finishUndo({ result: "undone", toast: consumed }); }
  else failUndo(new Error("offline"));
  await flush(); expect(c.inspect().pendingUndoToastId).toBeNull(); expect(calls).toBe(1); c.dispose();
});

it("old response cannot settle a new undo after host replacement", async () => {
  const clock = new ManualClock(T + 1000), backend = new MockAutoFitBackend({ nowMs: clock.now, schedule: null }), base = backend.toastClient();
  const toast = sampleToast(); let epoch = E; const replies: Array<(v: Awaited<ReturnType<typeof base.undoToast>>) => void> = [];
  const client = { ...base, getToastState: async () => ({ toast, surfaceEpoch: epoch }), undoToast: () => new Promise<Awaited<ReturnType<typeof base.undoToast>>>(r => replies.push(r)) };
  const c = new AutoFitToastController({ client, now: clock.now, setTimer: clock.setTimer, onError: () => {} });
  await c.start(); c.clickUndo(); epoch = "22222222222222222222222222222222"; await c.repullForHeight();
  c.clickUndo(); expect(replies).toHaveLength(2);
  replies[0]({ result: "undone", toast: { ...toast, phase: "consumed", revision: 2 } }); await flush();
  expect(c.inspect().pendingUndoToastId).toBe("toast-1");
  replies[1]({ result: "undone", toast: { ...toast, phase: "consumed", revision: 2 } }); await flush();
  expect(c.inspect().pendingUndoToastId).toBeNull(); c.dispose();
});
