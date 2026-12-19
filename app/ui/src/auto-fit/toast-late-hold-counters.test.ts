import { describe, expect, it } from "vitest";
import { MockAutoFitBackend, sampleToast } from "../ipc/m3a-auto-fit-mock";
import { toIpcError, invalidResponseError } from "../ipc/errors";
import type { AutoFitToastSnapshot, SetAutoFitToastHoldRequest, SetAutoFitToastHoldResponse } from "../ipc/m3a-auto-fit-shapes";
import { AutoFitToastController } from "./toast-controller";
import { ManualClock, flush } from "./test-clock";
const T=1760000001000;
async function setup(bFirst=false, epoch?: { value: string | undefined }, deferRelease = false) {
  const clock=new ManualClock(T+1000), backend=new MockAutoFitBackend({nowMs:clock.now,schedule:clock.setTimer,initialToast:{...sampleToast(),lifetimeMs:10000}});
  const base=backend.toastClient(); let held:AutoFitToastSnapshot|undefined, terminal:AutoFitToastSnapshot|undefined;
  const requests: {
    request: SetAutoFitToastHoldRequest;
    backend: Promise<SetAutoFitToastHoldResponse>;
    deliver: (r: SetAutoFitToastHoldResponse) => void;
  }[] = [];
  let processRelease: (() => void) | undefined;
  let handler:((s:AutoFitToastSnapshot)=>void)|undefined; const undos:string[]=[], holds:string[]=[];
  const client={...base,getToastState: epoch === undefined ? base.getToastState : async () => { const result = await base.getToastState(); return epoch.value === undefined ? { toast: result.toast } : { ...result, surfaceEpoch: epoch.value }; },onToastChanged:(h:(s:AutoFitToastSnapshot)=>void)=>{handler=h;return base.onToastChanged(s=>{
    if(s.held) { if(s.toastId==="toast-1") held=structuredClone(s); }
    else if(bFirst && s.toastId==="toast-1" && s.phase==="superseded") terminal=structuredClone(s);
    else h(s);
  });},setToastHold:(req: SetAutoFitToastHoldRequest) => new Promise<SetAutoFitToastHoldResponse>((deliver, reject) => {
    holds.push(req.toastId);
    const backendReply = deferRelease && req.action === "release" && req.toastId === "toast-1"
      ? new Promise<SetAutoFitToastHoldResponse>((resolve, rejectRelease) => {
          processRelease = () => { void base.setToastHold(req).then(resolve, rejectRelease); };
        })
      : base.setToastHold(req);
    void backendReply.catch(reject);
    requests.push({ request: req, backend: backendReply, deliver });
  }),
    undoToast:(req:Parameters<typeof base.undoToast>[0])=>{undos.push(req.toastId);return base.undoToast(req);}};
  const controller=new AutoFitToastController({client,now:clock.now,setTimer:clock.setTimer,fadeMs:0,onError:()=>{}});
  await controller.start(); await flush(); controller.pointerEnter(); await flush();
  const response = await requests[0].backend;
  expect(response.result).toBe("held"); expect(held?.hold?.remainingMs).toBe(9000);
  const pushHeld = () => handler!(held!);
  const replyOnly = async (index: number) => {
    const deferred = requests[index];
    deferred.deliver(await deferred.backend);
    await flush();
  };
  const reply=()=>{requests[0].deliver(response); pushHeld(); if(terminal) handler!(terminal);};
  return {clock,backend,controller,reply,replyOnly,pushHeld,undos,holds,requests,
    held:()=>held!, processRelease: () => processRelease!()};
}
describe("late hold counterexamples",()=>{
  for(const bFirst of [false,true]) {
    it(`late hold leave retains remaining, B first=${bFirst}`,async()=>{
      const h=await setup(bFirst); h.clock.advance(5000); h.backend.fitNewWindow(); await flush(); h.reply(); await flush();
      h.controller.pointerLeaveRetained("toast-1");
      expect(h.controller.retainedViews()[0]).toMatchObject({kind:"superseded",countdown:{expiresAtMs:T+15000,hold:null}});
      h.controller.dispose();
    });
    it(`retained A has no undo target, B first=${bFirst}`,async()=>{
      const h=await setup(bFirst); h.clock.advance(5000); h.backend.fitNewWindow(); await flush(); h.reply(); await flush();
      expect(h.controller.retainedViews()).toMatchObject([{kind:"superseded",toastId:"toast-1"}]);
      h.controller.clickUndo(); await flush(); expect(h.undos).toEqual(["toast-2"]); h.controller.dispose();
    });
  }
  it("leave before late hold reply releases at actual leave instant", async()=>{
    const h=await setup(); h.clock.advance(5000); h.backend.fitNewWindow(); await flush();
    h.clock.advance(1000); h.controller.pointerLeaveRetained("toast-1"); h.clock.advance(1000); h.reply(); await flush();
    expect(h.controller.retainedViews()[0]).toMatchObject({countdown:{expiresAtMs:T+16000,hold:null}}); h.controller.dispose();
  });
  it("late proof corrects the provisional remainder without resetting the local reentry", async()=>{
    const h=await setup(); h.clock.advance(5000);h.backend.fitNewWindow();await flush();
    h.controller.pointerLeaveRetained("toast-1");h.controller.pointerEnterRetained("toast-1");
    h.reply(); await flush();
    expect(h.controller.retainedViews()).toMatchObject([
      { countdown: { expiresAtMs: T + 45000, hold: { startedAtMs: T + 6000, remainingMs: 9000 } } },
    ]);
    h.controller.dispose();
  });
  it("old response and push after trusted session change do not revive old card",async()=>{
    const h=await setup(); h.controller.applyPull({...sampleToast(),sessionId:"new-session",toastId:"new-toast"}); await flush();
    h.reply(); await flush(); expect(h.controller.view()).toMatchObject({kind:"shown",toastId:"new-toast"});
    expect(h.controller.retainedViews()).toEqual([]); h.controller.dispose();
  });
  it("old response and push after eviction do not recreate oldest card",async()=>{
    const h=await setup(); h.backend.fitNewWindow(); await flush(); h.backend.fitNewWindow(); await flush();
    expect(h.controller.retainedViews().map(x=>x.toastId)).toEqual(["toast-2"]);
    h.reply(); await flush(); expect(h.controller.retainedViews().map(x=>x.toastId)).toEqual(["toast-2"]);
    expect(h.controller.view()).toMatchObject({kind:"shown",toastId:"toast-3"}); h.controller.dispose();
  });
  it("wrong-session held push does not alter retained card",async()=>{
    const h=await setup(); h.backend.fitNewWindow(); await flush();
    const before=h.controller.retainedViews(); h.controller.applyPush({...h.held(),sessionId:"wrong-session"});
    expect(h.controller.retainedViews()).toEqual(before); h.controller.dispose();
  });
});
describe("error classification",()=>{
  it("structured missing-command and invalid response can be distinguished",()=>{
    expect(toIpcError({code:"not_implemented",message:"unsupported",command:"dismiss_auto_fit_toast"}).code).toBe("not_implemented");
    expect(invalidResponseError()).toMatchObject({code:"invalid_argument",field:"response",reason:"contract_validation_failed"});
  });
  it("unstructured missing-command and generic transport both collapse to internal",()=>{
    expect(toIpcError("Command dismiss_auto_fit_toast not found")).toEqual(toIpcError(new Error("transport unavailable")));
    expect(toIpcError("Command dismiss_auto_fit_toast not found").code).toBe("internal");
  });
});

it("accepted hold confirmed after old local deadline retains the actual unexpired timeline", async () => {
  const h = await setup();
  h.clock.advance(5000); h.backend.fitNewWindow(); await flush();
  h.clock.advance(5000); await h.replyOnly(0);
  expect(h.controller.retainedViews()).toMatchObject([{ kind: "superseded", toastId: "toast-1", countdown: { expiresAtMs: T + 40000, hold: { startedAtMs: T + 1000, remainingMs: 9000 } } }]);
  h.controller.pointerLeaveRetained("toast-1");
  expect(h.controller.retainedViews()[0]).toMatchObject({ countdown: { expiresAtMs: T + 20000, hold: null } });
  h.controller.dispose();
});

it("unconfirmed or truly expired late hold never restores A", async () => {
  const h = await setup();
  h.clock.advance(5000); h.backend.fitNewWindow(); await flush();
  h.clock.advance(35000); h.reply(); await flush();
  expect(h.controller.retainedViews()).toEqual([]);
  h.controller.dispose();
});

it("late hold does not restore a card explicitly closed before its old deadline", async () => {
  const h = await setup();
  h.clock.advance(5000); h.backend.fitNewWindow(); await flush();
  h.controller.dismissRetained("toast-1"); h.clock.advance(5000); h.reply(); await flush();
  expect(h.controller.retainedViews()).toEqual([]);
  h.controller.dispose();
});

it("late hold does not restore a card displaced by another retained card", async () => {
  const h = await setup();
  h.clock.advance(5000); h.backend.fitNewWindow(); await flush();
  h.clock.advance(5000); h.backend.fitNewWindow(); await flush(); h.reply(); await flush();
  expect(h.controller.retainedViews().some(entry => entry.toastId === "toast-1")).toBe(false);
  h.controller.dispose();
});

it("late confirmation after old deadline respects an earlier leave instant", async () => {
  const h = await setup();
  h.clock.advance(5000); h.backend.fitNewWindow(); await flush();
  h.clock.advance(1000); h.controller.pointerLeaveRetained("toast-1");
  h.clock.advance(4000); h.reply(); await flush();
  expect(h.controller.retainedViews()).toMatchObject([{ toastId: "toast-1", countdown: { expiresAtMs: T + 16000, hold: null } }]);
  h.controller.dispose();
});

it("no accepted confirmation keeps the timed-out old card hidden", async () => {
  const h = await setup();
  h.clock.advance(5000); h.backend.fitNewWindow(); await flush();
  h.clock.advance(5000); await flush();
  expect(h.controller.retainedViews()).toEqual([]);
  h.controller.dispose();
});

it("a late accepted hold is discarded after a trusted session change", async () => {
  const h = await setup(); h.clock.advance(5000); h.backend.fitNewWindow(); await flush();
  h.controller.applyPull({ ...sampleToast(), sessionId: "new-session", toastId: "new-toast" });
  h.clock.advance(5000); h.reply(); await flush();
  expect(h.controller.retainedViews()).toEqual([]);
  expect(h.controller.view()).toMatchObject({ kind: "hidden" });
  h.controller.dispose();
});


it("a late accepted hold cannot cross a surface epoch ABA", async () => {
  const epoch: { value: string | undefined } = { value: "11111111111111111111111111111111" };
  const h = await setup(false, epoch); h.clock.advance(5000); h.backend.fitNewWindow(); await flush();
  epoch.value = undefined; await h.controller.repullForHeight();
  epoch.value = "11111111111111111111111111111111"; await h.controller.repullForHeight();
  h.clock.advance(5000); h.reply(); await flush();
  expect(h.controller.retainedViews()).toEqual([]); h.controller.dispose();
});

for (const bFirst of [false, true]) it(`held reply after old expiry and late replacement B first=${bFirst}`, async () => {
  const h = await setup(bFirst); h.clock.advance(10000); await flush();
  expect(h.controller.view().kind).toBe("hidden");
  h.backend.fitNewWindow(); await flush(); h.reply(); await flush();
  expect(h.controller.retainedViews()).toMatchObject([{ kind: "superseded", toastId: "toast-1", countdown: { expiresAtMs: T + 40000 } }]);
  expect(h.controller.view()).toMatchObject({ kind: "shown", toastId: "toast-2" }); h.controller.dispose();
});

it("late replacement after old expiry preserves the actual earlier pointer leave", async () => {
  const h = await setup(); h.clock.advance(4000); h.controller.pointerLeave();
  h.clock.advance(6000); h.backend.fitNewWindow(); await flush(); h.reply(); await flush();
  expect(h.controller.retainedViews()).toMatchObject([{ toastId: "toast-1", countdown: { expiresAtMs: T + 14000, hold: null } }]); h.controller.dispose();
});

it("late confirmation preserves a real leave and reentry without resetting reentry time", async () => {
  const h = await setup(); h.clock.advance(2000); h.controller.pointerLeave(); h.clock.advance(2000); h.controller.pointerEnter();
  h.clock.advance(6000); h.backend.fitNewWindow(); await flush(); h.reply(); await flush();
  expect(h.controller.retainedViews()).toMatchObject([{ toastId: "toast-1", countdown: { expiresAtMs: T + 42000, hold: { startedAtMs: T + 5000, remainingMs: 7000 } } }]); h.controller.dispose();
});

it("late confirmation does not revive after remaining time ended before reentry", async () => {
  const h = await setup(); h.clock.advance(1000); h.controller.pointerLeave(); h.clock.advance(10000); h.controller.pointerEnter();
  h.backend.fitNewWindow(); await flush(); h.reply(); await flush(); expect(h.controller.retainedViews()).toEqual([]); h.controller.dispose();
});

it("multiple leave and reentry preserve one second of remaining time", async () => {
  const h = await setup(); h.clock.advance(1000); h.controller.pointerLeave(); h.clock.advance(1000); h.controller.pointerEnter();
  h.clock.advance(1000); h.controller.pointerLeave(); h.clock.advance(7000); h.backend.fitNewWindow(); await flush(); h.reply(); await flush();
  expect(h.controller.retainedViews()).toMatchObject([{ toastId: "toast-1", countdown: { expiresAtMs: T + 12000, hold: null } }]); h.controller.dispose();
});

it("two complete leave reentry cycles survive late replacement", async () => {
  const h = await setup(); h.clock.advance(1000); h.controller.pointerLeave(); h.clock.advance(1000); h.controller.pointerEnter();
  h.clock.advance(1000); h.controller.pointerLeave(); h.clock.advance(1000); h.controller.pointerEnter();
  h.clock.advance(6000); h.backend.fitNewWindow(); await flush(); await h.replyOnly(0);
  expect(h.controller.retainedViews()).toMatchObject([{ toastId: "toast-1", countdown: { expiresAtMs: T + 42000, hold: { startedAtMs: T + 5000, remainingMs: 7000 } } }]); h.controller.dispose();
});


it("B can request hold while A reply remains pending", async () => {
  const h = await setup(); h.clock.advance(5000); h.backend.fitNewWindow(); await flush();
  h.controller.pointerEnter(); await flush(); expect(h.holds).toEqual(["toast-1", "toast-2"]); h.controller.dispose();
});

it.each([true, false])("A hangs while B completes hold and release, late A push=%s", async (pushA) => {
  const h = await setup(false, { value: "11111111111111111111111111111111" });
  h.clock.advance(5000);
  h.backend.fitNewWindow();
  await flush();
  h.controller.pointerEnter("toast-2");
  h.controller.pointerLeave("toast-1");
  await h.replyOnly(1);
  expect(h.holds).toEqual(["toast-1", "toast-2"]);
  h.clock.advance(1000);
  h.controller.pointerLeave("toast-2");
  await h.replyOnly(2);
  expect(h.requests.map(({ request }) => [request.toastId, request.action])).toEqual([
    ["toast-1", "hold"], ["toast-2", "hold"], ["toast-2", "release"],
  ]);
  const b = h.controller.inspect().toast;
  const baseline = h.controller.heightBaseline();
  expect(b).toMatchObject({ toastId: "toast-2", held: false, revision: 3 });
  expect(baseline).toMatchObject({ lastToastSeq: 2, lastRevision: 3 });
  h.clock.advance(4000);
  expect(h.controller.retainedViews()).toEqual([]);
  if (pushA) h.pushHeld();
  expect(h.controller.inspect().toast).toEqual(b);
  expect(h.controller.heightBaseline()).toEqual(baseline);
  expect(h.controller.retainedViews()).toEqual(pushA ? [
    { kind: "superseded", toastId: "toast-1", countdown: { lifetimeMs: 10000, expiresAtMs: T + 40000,
      hold: { startedAtMs: T + 1000, resumeAtMs: T + 31000, remainingMs: 9000 } } },
  ] : []);
  h.controller.dispose();
});

it("A's late response cannot settle B's hold or change B's pending leave", async () => {
  const h = await setup();
  h.clock.advance(5000);
  h.backend.fitNewWindow();
  await flush();
  h.controller.pointerEnter("toast-2");
  await flush();
  h.controller.pointerLeave("toast-1");
  h.controller.pointerLeave("toast-2");
  const b = h.controller.inspect().toast;
  await h.replyOnly(0);
  expect(h.controller.inspect()).toMatchObject({ toast: b, pendingHoverAction: "hold" });
  expect(h.holds).toEqual(["toast-1", "toast-2"]);
  await h.replyOnly(1);
  expect(h.requests[2].request).toMatchObject({ toastId: "toast-2", action: "release" });
  await h.replyOnly(2);
  expect(h.controller.inspect()).toMatchObject({ toast: { toastId: "toast-2", held: false }, pendingHoverAction: null });
  h.controller.dispose();
});

it("A's early held push transfers its pause even if the command reply never returns", async () => {
  const h = await setup();
  h.pushHeld();
  expect(h.controller.inspect()).toMatchObject({ toast: { toastId: "toast-1", held: true }, pendingHoverAction: null });
  h.clock.advance(5000);
  h.backend.fitNewWindow();
  await flush();
  h.controller.pointerEnter("toast-2");
  await h.replyOnly(1);
  expect(h.controller.retainedViews()).toMatchObject([
    { toastId: "toast-1", countdown: { expiresAtMs: T + 40000, hold: { startedAtMs: T + 1000, remainingMs: 9000 } } },
  ]);
  expect(h.controller.inspect()).toMatchObject({ toast: { toastId: "toast-2", held: true }, pendingHoverAction: null });
  expect(h.holds).toEqual(["toast-1", "toast-2"]);
  h.controller.dispose();
});

it("duplicate pointer events and confirmations keep the first real reentry cap", async () => {
  const h = await setup();
  h.clock.advance(500);
  h.controller.pointerEnter("toast-1");
  h.clock.advance(500);
  h.controller.pointerLeave("toast-1");
  h.clock.advance(500);
  h.controller.pointerLeave("toast-1");
  h.clock.advance(1500);
  h.controller.pointerEnter("toast-1");
  h.clock.advance(2000);
  h.backend.fitNewWindow();
  await flush();
  h.controller.pointerEnterRetained("toast-1");
  h.pushHeld();
  const retained = h.controller.retainedViews();
  expect(retained).toMatchObject([{
    toastId: "toast-1",
    countdown: { expiresAtMs: T + 41000, hold: { startedAtMs: T + 4000, remainingMs: 7000 } },
  }]);
  h.clock.advance(28000);
  h.controller.pointerEnterRetained("toast-1");
  h.pushHeld();
  await h.replyOnly(0);
  expect(h.controller.retainedViews()).toEqual(retained);
  expect(h.holds).toEqual(["toast-1"]);
  h.clock.advance(7000);
  expect(h.controller.retainedViews()).toEqual([]);
  h.controller.dispose();
});

it("a late held push cannot undo countdown exhaustion during a later capped hover", async () => {
  const h = await setup();
  h.clock.advance(1000);
  h.controller.pointerLeave("toast-1");
  h.clock.advance(2000);
  h.controller.pointerEnter("toast-1");
  h.clock.advance(5000);
  h.backend.fitNewWindow();
  await flush();
  h.clock.advance(32000);
  h.pushHeld();
  await h.replyOnly(0);
  expect(h.controller.retainedViews()).toEqual([]);
  h.controller.dispose();
});

it("wrong token, revision, phase or deadline does not prove the old hold", async () => {
  const h = await setup();
  h.clock.advance(5000);
  h.backend.fitNewWindow();
  await flush();
  h.clock.advance(5000);
  const held = h.held();
  for (const push of [
    { ...held, undoToken: "wrong-token" },
    { ...held, revision: held.revision + 1 },
    { ...held, phase: "superseded" as const },
    { ...held, expiresAtMs: held.expiresAtMs! + 1, hold: { ...held.hold!, remainingMs: held.hold!.remainingMs + 1 } },
  ]) {
    h.controller.applyPush(push);
    expect(h.controller.retainedViews()).toEqual([]);
  }
  h.pushHeld();
  expect(h.controller.retainedViews()).toMatchObject([{ toastId: "toast-1", countdown: { expiresAtMs: T + 40000 } }]);
  h.controller.dispose();
});

it("A's prior-epoch reply cannot settle a request from B after an epoch change", async () => {
  const epoch = { value: "11111111111111111111111111111111" };
  const h = await setup(false, epoch);
  h.clock.advance(5000);
  h.backend.fitNewWindow();
  await flush();
  epoch.value = "22222222222222222222222222222222";
  await h.controller.repullForHeight();
  h.controller.pointerEnter("toast-2");
  await flush();
  await h.replyOnly(0);
  h.pushHeld();
  expect(h.controller.inspect()).toMatchObject({ toast: { toastId: "toast-2" }, pendingHoverAction: "hold" });
  h.clock.advance(5000);
  expect(h.controller.retainedViews()).toEqual([]);
  await h.replyOnly(1);
  expect(h.controller.inspect().pendingHoverAction).toBeNull();
  h.controller.dispose();
});

it("A keeps the real leave time on replacement while its release reply hangs", async () => {
  const h = await setup(false, undefined, true);
  await h.replyOnly(0);
  h.clock.advance(2000);
  h.controller.pointerLeave("toast-1");
  await flush();
  expect(h.controller.inspect()).toMatchObject({ toast: { toastId: "toast-1", held: true }, pendingHoverAction: "release" });
  h.clock.advance(2000);
  h.backend.fitNewWindow();
  await flush();
  expect(h.controller.retainedViews()).toMatchObject([
    { toastId: "toast-1", countdown: { expiresAtMs: T + 12000, hold: null } },
  ]);
  h.controller.pointerEnter("toast-2");
  await flush();
  h.processRelease();
  await h.replyOnly(1);
  expect(h.controller.inspect()).toMatchObject({ toast: { toastId: "toast-2" }, pendingHoverAction: "hold" });
  h.controller.dispose();
});
