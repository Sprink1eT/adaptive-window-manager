import { describe, expect, it } from "vitest";
import { MockAutoFitBackend, sampleToast } from "../ipc/m3a-auto-fit-mock";
import { AutoFitToastController } from "./toast-controller";
import { ManualClock, flush } from "./test-clock";

const T = 1760000001000;
const E = "11111111111111111111111111111111";

describe("registration race", () => {
  it("repulls a successful snapshot without epoch when the host injected one", async () => {
    const clock = new ManualClock(T + 1000);
    const backend = new MockAutoFitBackend({ nowMs: clock.now, schedule: null });
    const base = backend.toastClient();
    let pulls = 0;
    const leases: unknown[] = [];
    const toast = { ...sampleToast(), expiresAtMs: T + 40000 };
    const client = {
      ...base,
      hasInjectedSurfaceEpoch: () => true,
      getToastState: async () => (++pulls === 1 ? { toast } : { toast, surfaceEpoch: E }),
      renewToastSurfaceLease: async (request: unknown) => { leases.push(request); return { result: "renewed" as const }; },
    };
    const controller = new AutoFitToastController({ client, now: clock.now, setTimer: clock.setTimer, onError: () => {} });
    await controller.start(); await flush();
    expect(pulls).toBe(1);
    clock.advance(1000); await flush();
    expect(pulls).toBe(2);
    expect(controller.heightBaseline()).toMatchObject({ surfaceEpoch: E });
    clock.advance(10000); await flush();
    expect(leases).toHaveLength(1);
    controller.dispose();
  });
});

it("limits missing-epoch retries and cancels on dispose", async () => {
  const clock = new ManualClock(T + 1000);
  const backend = new MockAutoFitBackend({ nowMs: clock.now, schedule: null });
  const base = backend.toastClient();
  let pulls = 0;
  const client = { ...base, hasInjectedSurfaceEpoch: () => true, getToastState: async () => { pulls++; return { toast: sampleToast() }; } };
  const controller = new AutoFitToastController({ client, now: clock.now, setTimer: clock.setTimer, onError: () => {} });
  await controller.start();
  for (const delay of [1000, 2000, 4000, 8000, 16000]) { clock.advance(delay); await flush(); }
  expect(pulls).toBe(5);
  controller.dispose(); clock.advance(100000); await flush(); expect(pulls).toBe(5);
});

it("missing-epoch retry is cancelled by dispose before timer fires", async () => {
  const clock = new ManualClock(T + 1000);
  const backend = new MockAutoFitBackend({ nowMs: clock.now, schedule: null });
  const base = backend.toastClient(); let pulls = 0;
  const client = { ...base, hasInjectedSurfaceEpoch: () => true, getToastState: async () => { pulls++; return { toast: sampleToast() }; } };
  const controller = new AutoFitToastController({ client, now: clock.now, setTimer: clock.setTimer, onError: () => {} });
  await controller.start(); controller.dispose(); clock.advance(2000); await flush(); expect(pulls).toBe(1);
});

it("newer reconciliation wins over a late initial response without epoch", async () => {
  const clock = new ManualClock(T + 1000);
  const backend = new MockAutoFitBackend({ nowMs: clock.now, schedule: null });
  const base = backend.toastClient(); let calls = 0;
  let first!: (value: Awaited<ReturnType<typeof base.getToastState>>) => void;
  const client = { ...base, hasInjectedSurfaceEpoch: () => true, getToastState: () => ++calls === 1
    ? new Promise<Awaited<ReturnType<typeof base.getToastState>>>(resolve => { first = resolve; })
    : Promise.resolve({ toast: sampleToast(), surfaceEpoch: E }) };
  const controller = new AutoFitToastController({ client, now: clock.now, setTimer: clock.setTimer, onError: () => {} });
  const start = controller.start(); await flush(); await controller.repullForHeight();
  first({ toast: sampleToast() }); await start; await flush();
  expect(controller.heightBaseline()).toMatchObject({ surfaceEpoch: E });
  clock.advance(2000); await flush(); expect(calls).toBe(2); controller.dispose();
});

it("real adapter retries early registered-epoch snapshot and reports empty with the injected token", async () => {
  const { mockIPC, clearMocks } = await import("@tauri-apps/api/mocks");
  const { TauriAutoFitToastClient } = await import("../ipc/m3a-auto-fit-client");
  const clock = new ManualClock(T + 1000);
  const backend = new MockAutoFitBackend({ nowMs: clock.now, schedule: null });
  const base = backend.toastClient();
  const adapter = new TauriAutoFitToastClient(); let pulls = 0;
  const reports: unknown[] = [];
  Object.defineProperty(window, "__awmSurfaceEpoch", { value: E, configurable: true });
  mockIPC((command, args) => {
    if (command === "get_auto_fit_toast_state") return ++pulls === 1 ? { toast: sampleToast() } : { toast: sampleToast(), surfaceEpoch: E };
    if (command === "report_toast_surface_empty") { reports.push(args); return { result: "hidden", toast: null }; }
    throw new Error(`unexpected command ${command}`);
  });
  const client = { ...base, getToastState: adapter.getToastState.bind(adapter), hasInjectedSurfaceEpoch: adapter.hasInjectedSurfaceEpoch.bind(adapter), reportToastSurfaceEmpty: adapter.reportToastSurfaceEmpty.bind(adapter) };
  const controller = new AutoFitToastController({ client, now: clock.now, setTimer: clock.setTimer, onError: () => {} });
  try {
    await controller.start(); clock.advance(1000); await flush();
    expect(pulls).toBe(2); expect(controller.heightBaseline()).toMatchObject({ surfaceEpoch: E });
    clock.advance(10000); await flush(); controller.reportSurfaceEmpty(); await flush();
    expect(reports).toEqual([{ request: { sessionId: "session-1", surfaceEpoch: E, lastToastSeq: 1, lastRevision: 1 } }]);
  } finally { controller.dispose(); Reflect.deleteProperty(window, "__awmSurfaceEpoch"); clearMocks(); }
});

it("push before early missing-epoch response survives bounded retry", async () => {
  const clock = new ManualClock(T + 1000);
  const backend = new MockAutoFitBackend({ nowMs: clock.now, schedule: null });
  const base = backend.toastClient(); let pulls = 0;
  let finish!: (value: Awaited<ReturnType<typeof base.getToastState>>) => void;
  let push!: (value: ReturnType<typeof sampleToast>) => void;
  const b = { ...sampleToast(), toastId: "toast-2", toastSeq: 2, undoToken: "undo-token-toast-2" };
  const client = { ...base, hasInjectedSurfaceEpoch: () => true,
    onToastChanged: async (h: typeof push) => { push = h; return () => {}; },
    getToastState: () => ++pulls === 1 ? new Promise<Awaited<ReturnType<typeof base.getToastState>>>(resolve => { finish = resolve; })
      : Promise.resolve({ toast: b, surfaceEpoch: E }) };
  const controller = new AutoFitToastController({ client, now: clock.now, setTimer: clock.setTimer, onError: () => {} });
  const start = controller.start(); await flush(); push(b); finish({ toast: null }); await start;
  expect(controller.view()).toMatchObject({ toastId: "toast-2" });
  clock.advance(1000); await flush(); expect(pulls).toBe(2);
  expect(controller.heightBaseline()).toMatchObject({ surfaceEpoch: E, lastToastSeq: 2 }); controller.dispose();
});
