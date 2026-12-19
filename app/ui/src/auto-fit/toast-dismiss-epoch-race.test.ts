import { expect, it } from "vitest";
import { sampleToast, MockAutoFitBackend } from "../ipc/m3a-auto-fit-mock";
import type { AutoFitToastSnapshot, DismissAutoFitToastRequest, DismissAutoFitToastResponse, GetAutoFitToastStateResponse } from "../ipc/m3a-auto-fit-shapes";
import { AutoFitToastController } from "./toast-controller";
import { ManualClock, flush } from "./test-clock";

const epoch = "11111111111111111111111111111111";
const nextEpoch = "22222222222222222222222222222222";
const a: AutoFitToastSnapshot = {
  ...sampleToast(), phase: "undo_failed", revision: 3, expiresAtMs: null, failureCategory: "window_closed",
};
const b: AutoFitToastSnapshot = { ...a, toastId: "toast-2", toastSeq: 2, undoToken: "undo-token-toast-2" };
const advanced = { ...b, revision: 4 };
const advancedAgain = { ...b, revision: 5 };

async function setup(closeBeforeAdoption: boolean) {
  const clock = new ManualClock(a.issuedAtMs + 1000);
  const base = new MockAutoFitBackend({ nowMs: clock.now, schedule: null }).toastClient();
  const requests: DismissAutoFitToastRequest[] = [];
  const replies: {
    resolve: (value: DismissAutoFitToastResponse) => void;
    reject: (error: Error) => void;
  }[] = [];
  const errors: unknown[] = [];
  let authority: GetAutoFitToastStateResponse = { toast: advanced, surfaceEpoch: epoch, retainedFailures: [a, advanced] };
  let push!: (snapshot: AutoFitToastSnapshot) => void;
  let finishFirstPull!: (value: GetAutoFitToastStateResponse) => void;
  let first = true;
  const client = {
    ...base,
    onToastChanged: async (handler: typeof push) => { push = handler; return () => {}; },
    getToastState: () => {
      if (!first) return Promise.resolve(authority);
      first = false;
      return new Promise<GetAutoFitToastStateResponse>((resolve) => { finishFirstPull = resolve; });
    },
    dismissToast: (request: DismissAutoFitToastRequest) => {
      requests.push(request);
      return new Promise<DismissAutoFitToastResponse>((resolve, reject) => { replies.push({ resolve, reject }); });
    },
  };
  const controller = new AutoFitToastController({
    client, now: clock.now, setTimer: clock.setTimer, fadeMs: 0,
    onError: (_operation, error) => errors.push(error),
  });
  const start = controller.start();
  await flush();
  push(b);
  expect(controller.view()).toMatchObject({ kind: "failed", toastId: b.toastId });
  if (closeBeforeAdoption) controller.dismissCurrent();
  finishFirstPull(closeBeforeAdoption ? authority : { ...authority, toast: b, retainedFailures: [a, b] });
  await start;
  expect(controller.heightBaseline()).toMatchObject({ surfaceEpoch: epoch });
  if (!closeBeforeAdoption) controller.dismissCurrent();
  expect(requests).toEqual([{
    sessionId: b.sessionId, toastId: b.toastId, undoToken: b.undoToken, expectedRevision: 3,
  }]);
  return {
    controller, requests, replies, errors,
    setAuthority: (value: GetAutoFitToastStateResponse) => { authority = value; },
  };
}

it("first epoch adoption preserves a stale close receipt and retries the advanced failure once", async () => {
  const h = await setup(true);
  h.replies[0].resolve({ result: "stale_state", toast: advanced });
  await flush();
  expect(h.requests.map(({ toastId, expectedRevision }) => [toastId, expectedRevision])).toEqual([
    [b.toastId, 3], [b.toastId, 4],
  ]);
  h.replies[1].resolve({ result: "dismissed", toast: { ...advancedAgain, dismissed: true } });
  await flush();
  expect(h.requests).toHaveLength(2);
  expect(h.controller.view().kind).toBe("hidden");
  expect(h.controller.retainedViews()).toMatchObject([{ kind: "failed", toastId: a.toastId }]);
  expect(h.controller.inspect().toast).toMatchObject({ toastId: b.toastId, revision: 5, dismissed: true });
  h.controller.dispose();
});

it.each(["transport failure", "stale other card", "retry exhausted"])(
  "first epoch adoption preserves unconfirmed failure bookkeeping after %s", async (result) => {
    const h = await setup(true);
    if (result === "transport failure") h.replies[0].reject(new Error("transport failed"));
    else if (result === "stale other card") h.replies[0].resolve({ result: "stale_state", toast: a });
    else {
      h.replies[0].resolve({ result: "stale_state", toast: advanced });
      await flush();
      expect(h.requests).toHaveLength(2);
      h.replies[1].resolve({ result: "stale_state", toast: advancedAgain });
    }
    await flush();
    expect(h.controller.view().kind).toBe("hidden");
    h.setAuthority({ toast: advancedAgain, surfaceEpoch: epoch, retainedFailures: [a, advancedAgain] });
    await h.controller.repullForHeight();
    expect(h.controller.view()).toMatchObject({ kind: "failed", toastId: b.toastId });
    expect(h.controller.retainedViews()).toMatchObject([{ kind: "failed", toastId: a.toastId }]);
    expect(h.requests.map(({ toastId }) => toastId)).toEqual(
      result === "retry exhausted" ? [b.toastId, b.toastId] : [b.toastId],
    );
    h.controller.dispose();
  },
);

it.each(["replacement", "epoch ABA"])("old-host dismissal callbacks are ignored after %s", async (change) => {
  const h = await setup(false);
  h.setAuthority({ toast: advanced, surfaceEpoch: nextEpoch, retainedFailures: [a, advanced] });
  await h.controller.repullForHeight();
  if (change === "epoch ABA") {
    h.setAuthority({ toast: advanced, surfaceEpoch: epoch, retainedFailures: [a, advanced] });
    await h.controller.repullForHeight();
  }
  h.replies[0].resolve({ result: "stale_state", toast: advanced });
  await flush();
  expect(h.requests).toHaveLength(1);
  expect(h.controller.view().kind).toBe("hidden");
  expect(h.controller.retainedViews()).toMatchObject([{ kind: "failed", toastId: a.toastId }]);
  h.controller.dispose();
});

it("old-host rejection cannot disable dismissal of another failure in the new host", async () => {
  const h = await setup(false);
  h.setAuthority({ toast: advanced, surfaceEpoch: nextEpoch, retainedFailures: [a, advanced] });
  await h.controller.repullForHeight();
  h.setAuthority({ toast: advanced, surfaceEpoch: epoch, retainedFailures: [a, advanced] });
  await h.controller.repullForHeight();
  h.replies[0].reject(Object.assign(new Error("old host missing command"), {
    code: "not_implemented", command: "dismiss_auto_fit_toast",
  }));
  await flush();
  expect(h.errors).toEqual([]);
  h.controller.dismissRetained(a.toastId);
  expect(h.requests.map(({ toastId }) => toastId)).toEqual([b.toastId, a.toastId]);
  await h.controller.repullForHeight();
  expect(h.controller.view().kind).toBe("hidden");
  h.controller.dispose();
});
