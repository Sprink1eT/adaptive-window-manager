import { describe, expect, it } from "vitest";
import { MockAutoFitBackend, sampleToast } from "../ipc/m3a-auto-fit-mock";
import { toIpcError, invalidResponseError } from "../ipc/errors";
import type { AutoFitToastSnapshot, SetAutoFitToastHoldResponse } from "../ipc/m3a-auto-fit-shapes";
import { AutoFitToastController } from "./toast-controller";
import { ManualClock, flush } from "./test-clock";
const T=1760000001000;
async function setup(bFirst=false, epoch?: { value: string | undefined }) {
  const clock=new ManualClock(T+1000), backend=new MockAutoFitBackend({nowMs:clock.now,schedule:clock.setTimer,initialToast:{...sampleToast(),lifetimeMs:10000}});
  const base=backend.toastClient(); let held:AutoFitToastSnapshot|undefined, terminal:AutoFitToastSnapshot|undefined;
  let response:SetAutoFitToastHoldResponse|undefined, deliver:((r:SetAutoFitToastHoldResponse)=>void)|undefined;
  let handler:((s:AutoFitToastSnapshot)=>void)|undefined; const undos:string[]=[], holds:string[]=[];
  const client={...base,getToastState: epoch === undefined ? base.getToastState : async () => { const result = await base.getToastState(); return epoch.value === undefined ? { toast: result.toast } : { ...result, surfaceEpoch: epoch.value }; },onToastChanged:(h:(s:AutoFitToastSnapshot)=>void)=>{handler=h;return base.onToastChanged(s=>{
    if(s.toastId==="toast-1" && s.held) held=structuredClone(s);
    else if(bFirst && s.toastId==="toast-1" && s.phase==="superseded") terminal=structuredClone(s);
    else h(s);
  });},setToastHold:(req:Parameters<typeof base.setToastHold>[0])=>new Promise<SetAutoFitToastHoldResponse>((resolve,reject)=>{holds.push(req.toastId);deliver=resolve;base.setToastHold(req).then(r=>response=r,reject);}),
    undoToast:(req:Parameters<typeof base.undoToast>[0])=>{undos.push(req.toastId);return base.undoToast(req);}};
  const controller=new AutoFitToastController({client,now:clock.now,setTimer:clock.setTimer,fadeMs:0,onError:()=>{}});
  await controller.start(); await flush(); controller.pointerEnter(); await flush();
  expect(response?.result).toBe("held"); expect(held?.hold?.remainingMs).toBe(9000);
  const reply=()=>{deliver!(response!); handler!(held!); if(terminal) handler!(terminal);};
  return {clock,backend,controller,reply,undos,holds,held:()=>held!};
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
  h.clock.advance(5000); h.reply(); await flush();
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
  h.clock.advance(6000); h.backend.fitNewWindow(); await flush(); h.reply(); await flush();
  expect(h.controller.retainedViews()).toMatchObject([{ toastId: "toast-1", countdown: { expiresAtMs: T + 42000, hold: { startedAtMs: T + 5000, remainingMs: 7000 } } }]); h.controller.dispose();
});


it("B can request hold while A reply remains pending", async () => {
  const h = await setup(); h.clock.advance(5000); h.backend.fitNewWindow(); await flush();
  h.controller.pointerEnter(); await flush(); expect(h.holds).toEqual(["toast-1", "toast-2"]); h.controller.dispose();
});
