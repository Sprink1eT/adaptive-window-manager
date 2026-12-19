import { describe, expect, it } from "vitest";
import { MockAutoFitBackend, sampleToast } from "../ipc/m3a-auto-fit-mock";
import { parseGetAutoFitToastStateResponse, parseRenewToastSurfaceLeaseRequest } from "../ipc/m3a-auto-fit-shapes";
import { AutoFitToastController } from "./toast-controller";
import { ManualClock, flush } from "./test-clock";
const T=1760000001000, E="11111111111111111111111111111111";

describe("#214 reconnect",()=>{
  it("parses epoch and retained failure from same snapshot",()=>{
    const a={...sampleToast(),phase:"undo_failed",revision:3,expiresAtMs:null,failureCategory:"window_closed"};
    const b={...sampleToast(),toastId:"toast-2",toastSeq:2,undoToken:"undo-token-toast-2"};
    const response=parseGetAutoFitToastStateResponse({toast:b,surfaceEpoch:E,retainedFailures:[a]});
    expect(response).toMatchObject({surfaceEpoch:E,retainedFailures:[{toastId:"toast-1"}]});
    expect(parseRenewToastSurfaceLeaseRequest({sessionId:"session-1",lastToastSeq:2,lastRevision:1,surfaceEpoch:E})).toMatchObject({surfaceEpoch:E});
    expect(()=>parseRenewToastSurfaceLeaseRequest({sessionId:"session-1",lastToastSeq:2,lastRevision:1})).toThrow();
  });
  it("recovers older failed record and sends bound epoch",async()=>{
    const clock=new ManualClock(T+1000);const backend=new MockAutoFitBackend({nowMs:clock.now,schedule:clock.setTimer});const base=backend.toastClient();
    backend.setNextUndoOutcome("window_closed");const a=(await base.getToastState()).toast!;
    await base.undoToast({sessionId:a.sessionId,toastId:a.toastId,undoToken:a.undoToken,expectedRevision:a.revision});
    const failed=(await base.getToastState()).toast!;backend.fitNewWindow();const b=(await base.getToastState()).toast!;
    const sent:unknown[]=[];const client={...base,getToastState:async()=>({toast:b,surfaceEpoch:E,retainedFailures:[failed]}),renewToastSurfaceLease:async(r:unknown)=>{sent.push(r);return {result:"renewed" as const};}};
    const controller=new AutoFitToastController({client,now:clock.now,setTimer:clock.setTimer,fadeMs:0});await controller.start();await flush();
    expect(controller.retainedViews()).toMatchObject([{kind:"failed",toastId:"toast-1"}]);
    clock.advance(10000);await flush();expect(sent).toContainEqual({sessionId:"session-1",lastToastSeq:2,lastRevision:2,surfaceEpoch:E});controller.dispose();
  });
  it("legacy snapshot without epoch does not renew",async()=>{
    const clock=new ManualClock(T+1000);const backend=new MockAutoFitBackend({nowMs:clock.now,schedule:null});const base=backend.toastClient();const sent:unknown[]=[];
    const controller=new AutoFitToastController({client:{...base,getToastState:async()=>({toast:{...sampleToast(),expiresAtMs:T+40000}}),renewToastSurfaceLease:async(r:unknown)=>{sent.push(r);return {result:"renewed" as const};}},now:clock.now,setTimer:clock.setTimer,fadeMs:0});
    await controller.start();await flush();clock.advance(10000);await flush();expect(sent).toEqual([]);controller.dispose();
  });
});


it("closing pushed B during reconnect preserves unrelated failure A", async () => {
  const clock = new ManualClock(T + 1000);
  const backend = new MockAutoFitBackend({nowMs:clock.now,schedule:null});
  const base=backend.toastClient();
  let finish!: (value: Awaited<ReturnType<typeof base.getToastState>>) => void;
  let push!: (value: ReturnType<typeof sampleToast>) => void;
  const client={...base,onToastChanged:async(h:typeof push)=>{push=h;return ()=>undefined;},getToastState:()=>new Promise<Awaited<ReturnType<typeof base.getToastState>>>(resolve=>{finish=resolve;})};
  const controller=new AutoFitToastController({client,now:clock.now,setTimer:clock.setTimer,fadeMs:0});
  const start=controller.start();await flush();
  const b={...sampleToast(),toastId:"toast-2",toastSeq:2,undoToken:"undo-token-toast-2"};push(b);await flush();
  const old={...sampleToast(),phase:"undo_failed" as const,revision:3,expiresAtMs:null,failureCategory:"window_closed" as const};
  controller.dismissCurrent();await flush();finish({toast:b,surfaceEpoch:E,retainedFailures:[old]});await start;await flush();
  expect(controller.view().kind).toBe("hidden");expect(controller.retainedViews()).toMatchObject([{kind:"failed",toastId:"toast-1"}]);controller.dispose();
});

it("late reconnect list cannot revive an old failure closed during pull", async () => {
  const clock=new ManualClock(T+1000);const backend=new MockAutoFitBackend({nowMs:clock.now,schedule:null});const base=backend.toastClient();
  let finish!: (value: Awaited<ReturnType<typeof base.getToastState>>) => void;
  let push!: (value: ReturnType<typeof sampleToast>) => void; let pulls=0;
  const b={...sampleToast(),toastId:"toast-2",toastSeq:2,undoToken:"undo-token-toast-2"};
  const client={...base,onToastChanged:async(h:typeof push)=>{push=h;return ()=>undefined;},getToastState:()=>++pulls===1?Promise.resolve({toast:b,surfaceEpoch:E}):new Promise<Awaited<ReturnType<typeof base.getToastState>>>(resolve=>{finish=resolve;})};
  const controller=new AutoFitToastController({client,now:clock.now,setTimer:clock.setTimer,fadeMs:0});await controller.start();
  const pull=controller.repullForHeight();await flush();
  const failed={...sampleToast(),phase:"undo_failed" as const,revision:3,expiresAtMs:null,failureCategory:"window_closed" as const};
  push({...failed,phase:"closed",revision:4,expiresAtMs:T+5000,changedAtMs:T+5000,failureCategory:undefined} as ReturnType<typeof sampleToast>);
  finish({toast:b,surfaceEpoch:E,retainedFailures:[failed]});await pull;await flush();
  expect(controller.retainedViews()).toEqual([]);controller.dispose();
});

it("fresh same-generation sync restores an unconfirmed failed-card close", async () => {
  const clock=new ManualClock(T+1000);const backend=new MockAutoFitBackend({nowMs:clock.now,schedule:null});const base=backend.toastClient();
  const b={...sampleToast(),toastId:"toast-2",toastSeq:2,undoToken:"undo-token-toast-2"};
  const failed={...sampleToast(),phase:"undo_failed" as const,revision:3,expiresAtMs:null,failureCategory:"window_closed" as const};
  const client={...base,getToastState:async()=>({toast:b,surfaceEpoch:E,retainedFailures:[failed]}),dismissToast:async()=>{throw new Error("offline");}};
  const controller=new AutoFitToastController({client,now:clock.now,setTimer:clock.setTimer,fadeMs:0,onError:()=>{}});
  await controller.start();await flush();expect(controller.retainedViews()).toHaveLength(1);
  controller.dismissRetained("toast-1");await flush();expect(controller.retainedViews()).toHaveLength(0);
  await controller.repullForHeight();await flush();expect(controller.retainedViews()).toMatchObject([{kind:"failed",toastId:"toast-1"}]);controller.dispose();
});

it("real Tauri adapter sends only injected document epoch in snapshot query", async () => {
  const { mockIPC, clearMocks } = await import("@tauri-apps/api/mocks");
  const { TauriAutoFitToastClient } = await import("../ipc/m3a-auto-fit-client");
  const seen: unknown[] = [];
  Object.defineProperty(window,"__awmSurfaceEpoch",{value:E,configurable:true});
  mockIPC((_cmd,args)=>{seen.push(args);return {toast:null,surfaceEpoch:E,retainedFailures:[]};});
  try {
    expect(await new TauriAutoFitToastClient().getToastState()).toMatchObject({surfaceEpoch:E});
    expect(seen).toEqual([{request:{surfaceEpoch:E}}]);
  } finally {
    Reflect.deleteProperty(window,"__awmSurfaceEpoch");clearMocks();
  }
});

it("real adapter rejects a snapshot that claims a different document epoch", async () => {
  const { mockIPC, clearMocks } = await import("@tauri-apps/api/mocks");
  const { TauriAutoFitToastClient } = await import("../ipc/m3a-auto-fit-client");
  Object.defineProperty(window,"__awmSurfaceEpoch",{value:E,configurable:true});
  mockIPC(()=>({toast:null,surfaceEpoch:"22222222222222222222222222222222"}));
  try { await expect(new TauriAutoFitToastClient().getToastState()).rejects.toMatchObject({code:"invalid_argument",field:"response"}); }
  finally {Reflect.deleteProperty(window,"__awmSurfaceEpoch");clearMocks();}
});

it("stale-null close remains unconfirmed and fresh sync may restore failure", async () => {
  const clock=new ManualClock(T+1000);const backend=new MockAutoFitBackend({nowMs:clock.now,schedule:null});const base=backend.toastClient();
  const b={...sampleToast(),toastId:"toast-2",toastSeq:2,undoToken:"undo-token-toast-2"};
  const failed={...sampleToast(),phase:"undo_failed" as const,revision:3,expiresAtMs:null,failureCategory:"window_closed" as const};
  const client={...base,getToastState:async()=>({toast:b,surfaceEpoch:E,retainedFailures:[failed]}),dismissToast:async()=>({result:"stale_state" as const,toast:null})};
  const controller=new AutoFitToastController({client,now:clock.now,setTimer:clock.setTimer,fadeMs:0});await controller.start();
  controller.dismissRetained("toast-1");await flush();await controller.repullForHeight();await flush();
  expect(controller.retainedViews()).toMatchObject([{kind:"failed",toastId:"toast-1"}]);controller.dispose();
});

it("newer B push during first pull still permits recovery of unaffected old failure A", async () => {
  const clock=new ManualClock(T+1000);const backend=new MockAutoFitBackend({nowMs:clock.now,schedule:null});const base=backend.toastClient();
  let finish!: (value: Awaited<ReturnType<typeof base.getToastState>>) => void;
  let push!: (value: ReturnType<typeof sampleToast>) => void;
  const a={...sampleToast(),phase:"undo_failed" as const,revision:3,expiresAtMs:null,failureCategory:"window_closed" as const};
  const b={...sampleToast(),toastId:"toast-2",toastSeq:2,undoToken:"undo-token-toast-2"};
  const client={...base,onToastChanged:async(h:typeof push)=>{push=h;return ()=>undefined;},getToastState:()=>new Promise<Awaited<ReturnType<typeof base.getToastState>>>(resolve=>{finish=resolve;})};
  const controller=new AutoFitToastController({client,now:clock.now,setTimer:clock.setTimer,fadeMs:0});const start=controller.start();await flush();push(b);
  finish({toast:b,surfaceEpoch:E,retainedFailures:[a]});await start;await flush();
  expect(controller.retainedViews()).toMatchObject([{kind:"failed",toastId:"toast-1"}]);controller.dispose();
});

it("a newer old-card failure push wins over the older reconnect list", async () => {
  const clock=new ManualClock(T+1000);const backend=new MockAutoFitBackend({nowMs:clock.now,schedule:null});const base=backend.toastClient();
  let finish!: (value: Awaited<ReturnType<typeof base.getToastState>>) => void; let push!: (value: ReturnType<typeof sampleToast>) => void;
  const a={...sampleToast(),phase:"undo_failed" as const,revision:3,expiresAtMs:null,failureCategory:"window_closed" as const};
  const b={...sampleToast(),toastId:"toast-2",toastSeq:2,undoToken:"undo-token-toast-2"};
  const client={...base,onToastChanged:async(h:typeof push)=>{push=h;return ()=>undefined;},getToastState:()=>new Promise<Awaited<ReturnType<typeof base.getToastState>>>(resolve=>{finish=resolve;})};
  const controller=new AutoFitToastController({client,now:clock.now,setTimer:clock.setTimer,fadeMs:0});const start=controller.start();await flush();push(b);push({...a,revision:4,failureCategory:"moved_by_user"});
  finish({toast:b,surfaceEpoch:E,retainedFailures:[a]});await start;await flush();
  expect(controller.retainedViews()).toMatchObject([{kind:"failed",toastId:"toast-1",category:"moved_by_user"}]);controller.dispose();
});

it("closing B during reconnect does not discard unrelated retained failure A", async () => {
  const clock = new ManualClock(T + 1000);
  const backend = new MockAutoFitBackend({ nowMs: clock.now, schedule: null });
  const base = backend.toastClient();
  let finish!: (value: Awaited<ReturnType<typeof base.getToastState>>) => void;
  let push!: (value: ReturnType<typeof sampleToast>) => void;
  const a = { ...sampleToast(), phase: "undo_failed" as const, revision: 3, expiresAtMs: null, failureCategory: "window_closed" as const };
  const b = { ...sampleToast(), toastId: "toast-2", toastSeq: 2, undoToken: "undo-token-toast-2" };
  const client = { ...base, onToastChanged: async (h: typeof push) => { push = h; return () => {}; }, getToastState: () => new Promise<Awaited<ReturnType<typeof base.getToastState>>>(resolve => { finish = resolve; }) };
  const controller = new AutoFitToastController({ client, now: clock.now, setTimer: clock.setTimer, onError: () => {} });
  const start = controller.start(); await flush(); push(b); controller.dismissCurrent(); await flush();
  finish({ toast: b, surfaceEpoch: E, retainedFailures: [a] }); await start; await flush();
  expect(controller.view().kind).toBe("hidden");
  expect(controller.retainedViews()).toMatchObject([{ kind: "failed", toastId: "toast-1" }]);
  controller.dispose();
});

it("a pull begun before closing A cannot restore that same card", async () => {
  const clock = new ManualClock(T + 1000);
  const backend = new MockAutoFitBackend({ nowMs: clock.now, schedule: null });
  const base = backend.toastClient(); let pulls = 0;
  let finish!: (value: Awaited<ReturnType<typeof base.getToastState>>) => void;
  const a = { ...sampleToast(), phase: "undo_failed" as const, revision: 3, expiresAtMs: null, failureCategory: "window_closed" as const };
  const b = { ...sampleToast(), toastId: "toast-2", toastSeq: 2, undoToken: "undo-token-toast-2" };
  const client = { ...base, getToastState: () => ++pulls === 1 ? Promise.resolve({ toast: b, surfaceEpoch: E, retainedFailures: [a] }) :
    new Promise<Awaited<ReturnType<typeof base.getToastState>>>(resolve => { finish = resolve; }),
    dismissToast: async () => { throw new Error("unconfirmed"); } };
  const controller = new AutoFitToastController({ client, now: clock.now, setTimer: clock.setTimer, onError: () => {} });
  await controller.start(); expect(controller.retainedViews()).toHaveLength(1);
  const pending = controller.repullForHeight(); await flush(); controller.dismissRetained("toast-1"); await flush();
  finish({ toast: b, surfaceEpoch: E, retainedFailures: [a] }); await pending; await flush();
  expect(controller.retainedViews()).toEqual([]); controller.dispose();
});

it("a late failure from a retired session cannot recreate an old card", async () => {
  const clock = new ManualClock(T + 1000);
  const backend = new MockAutoFitBackend({ nowMs: clock.now, schedule: null });
  const base = backend.toastClient(); let push!: (value: ReturnType<typeof sampleToast>) => void;
  const a = sampleToast();
  const client = { ...base, onToastChanged: async (h: typeof push) => { push = h; return () => {}; }, getToastState: async () => ({ toast: a, surfaceEpoch: E }) };
  const controller = new AutoFitToastController({ client, now: clock.now, setTimer: clock.setTimer, onError: () => {} });
  await controller.start(); push({ ...a, phase: "consumed", revision: 2 });
  controller.applyPull({ ...a, sessionId: "session-new", toastId: "new-toast" });
  push({ ...a, phase: "undo_failed", revision: 3, expiresAtMs: null, failureCategory: "window_closed" });
  expect(controller.retainedViews()).toEqual([]); expect(controller.view()).toMatchObject({ toastId: "new-toast" }); controller.dispose();
});
