import { describe, expect, it } from "vitest";
import { MockAutoFitBackend, sampleToast } from "../ipc/m3a-auto-fit-mock";
import { parseDismissAutoFitToastResponse, type AutoFitToastSnapshot, type SetAutoFitToastHoldResponse } from "../ipc/m3a-auto-fit-shapes";
import { AutoFitToastController } from "./toast-controller";
import { ManualClock, flush } from "./test-clock";

const T = 1760000001000;

describe("ae773e4 delayed hold and dismiss reply", () => {
  it.each([false, true])("accepted hold delivered after supersession: expected contract=%s", async (contract) => {
    const clock = new ManualClock(T + 1000);
    const backend = new MockAutoFitBackend({ nowMs: clock.now, schedule: clock.setTimer, initialToast: { ...sampleToast(), lifetimeMs: 10000 } });
    const base = backend.toastClient();
    let delayedPush: AutoFitToastSnapshot | undefined;
    let deliver: ((value: SetAutoFitToastHoldResponse) => void) | undefined;
    let heldResponse: SetAutoFitToastHoldResponse | undefined;
    let push: ((value: AutoFitToastSnapshot) => void) | undefined;
    const client = {
      ...base,
      onToastChanged: (handler: (snapshot: AutoFitToastSnapshot) => void) => {
        push = handler;
        return base.onToastChanged((snapshot) => {
          if (snapshot.toastId === "toast-1" && snapshot.held) delayedPush = structuredClone(snapshot);
          else handler(snapshot);
        });
      },
      setToastHold: (request: Parameters<typeof base.setToastHold>[0]) => {
        const result = base.setToastHold(request);
        return new Promise<SetAutoFitToastHoldResponse>((resolve, reject) => {
          deliver = resolve;
          result.then((value) => { heldResponse = value; }, reject);
        });
      },
    };
    const controller = new AutoFitToastController({client, now: clock.now, setTimer: clock.setTimer, fadeMs: 0});
    await controller.start(); await flush();
    controller.pointerEnter(); await flush();
    expect(heldResponse?.result).toBe("held");
    expect(delayedPush?.hold?.startedAtMs).toBe(T + 1000);
    clock.advance(5000); backend.fitNewWindow(); await flush();
    expect(controller.view()).toMatchObject({ kind: "shown", toastId: "toast-2" });
    expect(controller.retainedViews()).toMatchObject([{kind:"superseded",toastId:"toast-1"}]);
    expect((await base.getToastState()).toast).toMatchObject({toastId:"toast-2", held:false});
    deliver!(heldResponse!); push!(delayedPush!); await flush();
    const observed = controller.retainedViews()[0];
    controller.pointerLeaveRetained("toast-1");
    const afterLeave = controller.retainedViews()[0];
    if (contract) {
      expect(observed).toMatchObject({countdown:{expiresAtMs:T+40000,hold:{startedAtMs:T+1000,remainingMs:9000}}});
      expect(afterLeave).toMatchObject({countdown:{expiresAtMs:T+15000,hold:null}});
    } else {
      expect(observed).toMatchObject({countdown:{expiresAtMs:T+40000,hold:{startedAtMs:T+1000,remainingMs:9000}}});
      expect(afterLeave).toMatchObject({countdown:{expiresAtMs:T+15000,hold:null}});
    }
    expect(controller.view()).toMatchObject({kind:"shown",toastId:"toast-2"});
    controller.dispose();
  });
  for (const committed of [true, false]) {
    it(`A parse rejection committed=${committed}; subsequent B user close reaches healthy backend`, async () => {
      const clock = new ManualClock(T + 1000);
      const backend = new MockAutoFitBackend({ nowMs: clock.now, schedule: clock.setTimer });
      const base = backend.toastClient(); const sent: string[] = [];
      const client = {...base, dismissToast: async (req: Parameters<NonNullable<typeof base.dismissToast>>[0]) => {
        sent.push(req.toastId);
        if (req.toastId === "toast-1") {
          if (committed) await base.dismissToast!(req);
          return parseDismissAutoFitToastResponse({ result: "dismissed" });
        }
        return base.dismissToast!(req);
      }};
      const controller = new AutoFitToastController({client, now:clock.now, setTimer:clock.setTimer, fadeMs:0, onError:()=>{}});
      await controller.start(); await flush(); controller.dismissCurrent(); await flush();
      const snapshotA = (await base.getToastState()).toast;
      expect(snapshotA?.toastId).toBe("toast-1");
      expect(snapshotA?.dismissed === true).toBe(committed);
      backend.fitNewWindow(); await flush();
      expect(controller.view()).toMatchObject({kind:"shown",toastId:"toast-2"});
      controller.dismissCurrent(); await flush();
      expect(sent).toEqual(["toast-1","toast-2"]);
      controller.dispose();
    });
  }
  it("old backend missing command retains disabled compatibility behavior", async () => {
    const clock=new ManualClock(T+1000); const backend=new MockAutoFitBackend({nowMs:clock.now,schedule:clock.setTimer});
    backend.setDismissAndLeaseSupported(false); const base=backend.toastClient(); const sent:string[]=[];
    const client={...base,dismissToast:(r:Parameters<NonNullable<typeof base.dismissToast>>[0])=>{sent.push(r.toastId);return base.dismissToast!(r);}};
    const controller=new AutoFitToastController({client,now:clock.now,setTimer:clock.setTimer,fadeMs:0,onError:()=>{}});
    await controller.start(); await flush(); controller.dismissCurrent(); await flush(); backend.fitNewWindow(); await flush(); controller.dismissCurrent(); await flush();
    expect(sent).toEqual(["toast-1"]); controller.dispose();
  });
});
