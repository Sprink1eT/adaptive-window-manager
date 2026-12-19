import { expect, it } from "vitest";
import { sampleToast, MockAutoFitBackend } from "../ipc/m3a-auto-fit-mock";
import type { AutoFitToastSnapshot, GetAutoFitToastStateResponse, SetAutoFitToastHoldRequest, SetAutoFitToastHoldResponse } from "../ipc/m3a-auto-fit-shapes";
import { AutoFitToastController } from "./toast-controller";
import { ManualClock, flush } from "./test-clock";

const initial: AutoFitToastSnapshot = { ...sampleToast(), lifetimeMs: 10000 };
const T = initial.issuedAtMs;
const firstEpoch = "11111111111111111111111111111111";
const nextEpoch = "22222222222222222222222222222222";
const held: AutoFitToastSnapshot = {
  ...initial, revision: 2, held: true, changedAtMs: T + 1000, expiresAtMs: T + 40000,
  hold: { startedAtMs: T + 1000, resumeAtMs: T + 31000, remainingMs: 9000 },
};
const released: AutoFitToastSnapshot = {
  ...initial, revision: 3, changedAtMs: T + 2000, expiresAtMs: T + 11000,
};

async function setup() {
  const clock = new ManualClock(T + 1000);
  const base = new MockAutoFitBackend({ nowMs: clock.now, schedule: null }).toastClient();
  const requests: SetAutoFitToastHoldRequest[] = [];
  const replies: {
    resolve: (response: SetAutoFitToastHoldResponse) => void;
    reject: (error: Error) => void;
  }[] = [];
  const errors: unknown[] = [];
  const authority = { surfaceEpoch: firstEpoch, toast: initial };
  const reads = { count: 0, next: [] as Array<() => Promise<GetAutoFitToastStateResponse>> };
  const deferRead = () => {
    let resolve!: (response: GetAutoFitToastStateResponse) => void;
    let reject!: (error: Error) => void;
    reads.next.push(() => new Promise<GetAutoFitToastStateResponse>((fulfill, fail) => {
      resolve = fulfill;
      reject = fail;
    }));
    return {
      resolve: (response: GetAutoFitToastStateResponse) => resolve(response),
      reject: (error: Error) => reject(error),
    };
  };
  let push!: (toast: AutoFitToastSnapshot) => void;
  const client = {
    ...base,
    getToastState: async () => {
      reads.count++;
      return reads.next.shift()?.() ?? { ...authority };
    },
    onToastChanged: async (handler: typeof push) => { push = handler; return () => {}; },
    setToastHold: (request: SetAutoFitToastHoldRequest) => {
      requests.push(request);
      return new Promise<SetAutoFitToastHoldResponse>((resolve, reject) => { replies.push({ resolve, reject }); });
    },
  };
  const controller = new AutoFitToastController({
    client, now: clock.now, setTimer: clock.setTimer, onError: (_operation, error) => errors.push(error),
  });
  await controller.start();
  controller.pointerEnter();
  return { controller, clock, authority, requests, replies, errors, reads, deferRead,
    push: (toast: AutoFitToastSnapshot) => push(toast) };
}

it.each([false, true])("a held push settles a permanently pending hold, leave before push=%s", async (intentFirst) => {
  const h = await setup();
  if (intentFirst) h.controller.pointerLeave();
  h.push(held);
  if (!intentFirst) h.controller.pointerLeave();
  expect(h.requests.map(({ action, expectedRevision }) => [action, expectedRevision])).toEqual([["hold", 1], ["release", 2]]);
  expect(h.controller.inspect().pendingHoverAction).toBe("release");
  h.controller.dispose();
});

it.each([false, true])("a released push settles a permanently pending release, reentry before push=%s", async (intentFirst) => {
  const h = await setup();
  h.replies[0].resolve({ result: "held", toast: held });
  await flush();
  h.clock.advance(1000);
  h.controller.pointerLeave();
  if (intentFirst) h.controller.pointerEnter();
  h.push(released);
  if (!intentFirst) h.controller.pointerEnter();
  expect(h.requests.map(({ action, expectedRevision }) => [action, expectedRevision])).toEqual([
    ["hold", 1], ["release", 2], ["hold", 3],
  ]);
  expect(h.controller.inspect().pendingHoverAction).toBe("hold");
  h.controller.dispose();
});

it.each(["success", "rejection"])("delayed hold %s and repeated pushes cannot settle or restart the new release", async (outcome) => {
  const h = await setup();
  h.push({ ...held, sessionId: "other-session" });
  h.push(initial);
  expect(h.controller.inspect().pendingHoverAction).toBe("hold");
  h.controller.pointerLeave();
  h.push(held);
  h.push(held);
  h.push(initial);
  if (outcome === "success") h.replies[0].resolve({ result: "held", toast: held });
  else h.replies[0].reject(new Error("late hold failure"));
  await flush();
  expect(h.requests.map(({ action }) => action)).toEqual(["hold", "release"]);
  expect(h.controller.inspect()).toMatchObject({ toast: { revision: 2, held: true }, pendingHoverAction: "release" });
  expect(h.errors).toEqual([]);
  h.push(released);
  h.push(held);
  h.push(released);
  expect(h.controller.inspect()).toMatchObject({ toast: { revision: 3, held: false }, pendingHoverAction: null });
  expect(h.requests).toHaveLength(2);
  h.controller.dispose();
});

it.each([
  { ...held, undoToken: "wrong-token" },
  { ...held, revision: 3 },
  { ...initial, revision: 2 },
])("a newer snapshot cannot settle a mismatched hold %#", async (incoming) => {
  const h = await setup();
  h.controller.pointerLeave();
  h.push(incoming);
  expect(h.requests).toHaveLength(1);
  expect(h.controller.inspect().pendingHoverAction).toBe("hold");
  h.controller.dispose();
});

it("push confirmation preserves earlier pointer transitions when the card later becomes old", async () => {
  const h = await setup();
  h.clock.advance(1000);
  h.controller.pointerLeave();
  h.clock.advance(2000);
  h.controller.pointerEnter();
  h.push(held);
  h.push({ ...initial, toastId: "toast-2", toastSeq: 2, undoToken: "undo-token-toast-2" });
  expect(h.controller.retainedViews()).toMatchObject([
    { toastId: "toast-1", countdown: { hold: { startedAtMs: T + 4000, remainingMs: 7000 } } },
  ]);
  h.controller.dispose();
});

it("an ambiguous held push after an epoch change needs a same-epoch readback", async () => {
  const h = await setup();
  h.authority.surfaceEpoch = nextEpoch;
  await h.controller.repullForHeight();
  expect(h.requests.map(({ action }) => action)).toEqual(["hold", "hold"]);
  h.controller.pointerLeave();
  h.authority.surfaceEpoch = "33333333333333333333333333333333";
  h.authority.toast = held;
  h.push(held);
  await flush();
  expect(h.controller.inspect()).toMatchObject({ toast: { revision: 1 }, pendingHoverAction: "hold" });
  expect(h.requests).toHaveLength(2);
  h.authority.surfaceEpoch = nextEpoch;
  await h.controller.repullForHeight();
  expect(h.controller.inspect().pendingHoverAction).toBe("release");
  expect(h.requests.map(({ action }) => action)).toEqual(["hold", "hold", "release"]);
  h.replies[0].resolve({ result: "held", toast: held });
  await flush();
  expect(h.controller.inspect().pendingHoverAction).toBe("release");
  expect(h.requests).toHaveLength(3);
  h.controller.dispose();
});

it("an ambiguous old push with no reissued hold must verify the new epoch before releasing", async () => {
  const h = await setup();
  h.controller.pointerLeave();
  h.authority.surfaceEpoch = nextEpoch;
  await h.controller.repullForHeight();
  h.authority.toast = held;
  const before = h.reads.count;
  h.push(held);
  h.push(held);
  expect(h.requests).toHaveLength(1);
  await flush();
  expect(h.controller.inspect()).toMatchObject({ toast: { revision: 2 }, pendingHoverAction: "release" });
  expect(h.requests.map(({ action }) => action)).toEqual(["hold", "release"]);
  expect(h.reads.count).toBe(before + 1);
  h.controller.dispose();
});

it("old-epoch push cannot restore a retired card that reissued the same hold", async () => {
  const h = await setup();
  h.authority.surfaceEpoch = nextEpoch;
  await h.controller.repullForHeight();
  h.push({ ...initial, toastId: "toast-2", toastSeq: 2, undoToken: "undo-token-toast-2" });
  h.clock.advance(9000);
  h.push(held);
  await flush();
  expect(h.controller.retainedViews()).toEqual([]);
  h.replies[0].resolve({ result: "held", toast: held });
  await flush();
  expect(h.controller.retainedViews()).toEqual([]);
  h.replies[1].resolve({ result: "held", toast: held });
  await flush();
  expect(h.controller.retainedViews()).toMatchObject([{ toastId: "toast-1", countdown: { expiresAtMs: T + 40000 } }]);
  h.controller.dispose();
});

it.each(["success", "rejection"])("late release %s leaves the new hold in flight", async (outcome) => {
  const h = await setup();
  h.push(held);
  h.clock.advance(1000);
  h.controller.pointerLeave();
  h.controller.pointerEnter();
  h.push(released);
  if (outcome === "success") h.replies[1].resolve({ result: "released", toast: released });
  else h.replies[1].reject(new Error("late release failure"));
  await flush();
  expect(h.controller.inspect()).toMatchObject({ toast: { revision: 3 }, pendingHoverAction: "hold" });
  expect(h.requests.map(({ action }) => action)).toEqual(["hold", "release", "hold"]);
  expect(h.errors).toEqual([]);
  h.controller.dispose();
});

it("a release push after the pause cap uses the original expiry", async () => {
  const h = await setup();
  h.push(held);
  h.clock.advance(31000);
  h.controller.pointerLeave();
  h.controller.pointerEnter();
  h.push({ ...released, changedAtMs: T + 32000, expiresAtMs: T + 40000 });
  expect(h.controller.inspect()).toMatchObject({
    toast: { revision: 3, expiresAtMs: T + 40000 }, pendingHoverAction: "hold",
  });
  expect(h.requests.map(({ action }) => action)).toEqual(["hold", "release", "hold"]);
  h.controller.dispose();
});

it("a released push with the wrong expiry does not settle the active release", async () => {
  const h = await setup();
  h.push(held);
  h.clock.advance(1000);
  h.controller.pointerLeave();
  h.controller.pointerEnter();
  h.push({ ...released, expiresAtMs: T + 12000 });
  expect(h.controller.inspect().pendingHoverAction).toBe("release");
  expect(h.requests.map(({ action }) => action)).toEqual(["hold", "release"]);
  h.controller.dispose();
});

async function setupAmbiguousHold() {
  const h = await setup();
  h.authority.surfaceEpoch = nextEpoch;
  await h.controller.repullForHeight();
  expect(h.requests.map(({ action }) => action)).toEqual(["hold", "hold"]);
  h.controller.pointerLeave();
  return h;
}

it.each(["rejects", "returns the old snapshot", "omits the epoch"])("a new valid push can verify again after readback %s", async (result) => {
  const h = await setupAmbiguousHold();
  const before = h.reads.count;
  const first = h.deferRead();
  h.push(held);
  if (result === "rejects") first.reject(new Error("readback failed"));
  else if (result === "returns the old snapshot") first.resolve({ surfaceEpoch: nextEpoch, toast: initial });
  else first.resolve({ toast: held });
  await flush();
  expect(h.reads.count).toBe(before + 1);
  expect(h.controller.inspect()).toMatchObject({ toast: { revision: 1 }, pendingHoverAction: "hold" });
  h.authority.toast = held;
  h.push(held);
  await flush();
  expect(h.reads.count).toBe(before + 2);
  expect(h.controller.inspect()).toMatchObject({ toast: { revision: 2 }, pendingHoverAction: "release" });
  expect(h.requests.map(({ action }) => action)).toEqual(["hold", "hold", "release"]);
  h.controller.dispose();
});

it("pushes received during the first readback leave one trailing verification", async () => {
  const h = await setupAmbiguousHold();
  const before = h.reads.count;
  const first = h.deferRead();
  const following = h.deferRead();
  h.push(held);
  for (let i = 0; i < 30; i++) h.push(held);
  expect(h.reads.count).toBe(before + 1);
  first.resolve({ surfaceEpoch: nextEpoch, toast: initial });
  await flush();
  expect(h.reads.count).toBe(before + 2);
  for (let i = 0; i < 30; i++) h.push(held);
  expect(h.reads.count).toBe(before + 2);
  following.resolve({ surfaceEpoch: nextEpoch, toast: held });
  await flush();
  h.push(held);
  expect(h.reads.count).toBe(before + 2);
  expect(h.requests.map(({ action }) => action)).toEqual(["hold", "hold", "release"]);
  h.controller.dispose();
});

it("duplicate bursts cannot loop after two failed readbacks, but a later push can verify", async () => {
  const h = await setupAmbiguousHold();
  const before = h.reads.count;
  const first = h.deferRead();
  const following = h.deferRead();
  for (let i = 0; i < 30; i++) h.push(held);
  expect(h.reads.count).toBe(before + 1);
  first.reject(new Error("first readback failed"));
  await flush();
  expect(h.reads.count).toBe(before + 2);
  for (let i = 0; i < 30; i++) h.push(held);
  following.reject(new Error("trailing readback failed"));
  await flush();
  h.clock.advance(1000);
  await flush();
  expect(h.reads.count).toBe(before + 2);
  expect(h.requests).toHaveLength(2);
  h.authority.toast = held;
  h.push(held);
  await flush();
  expect(h.reads.count).toBe(before + 3);
  expect(h.requests.map(({ action }) => action)).toEqual(["hold", "hold", "release"]);
  h.controller.dispose();
});

it.each(["epoch", "dispose", "retire", "newer revision"])(
  "a late readback cannot confirm or queue another read after %s", async (change) => {
    const h = await setupAmbiguousHold();
    const first = h.deferRead();
    h.push(held);
    h.push(held);
    if (change === "epoch") {
      h.authority.surfaceEpoch = "33333333333333333333333333333333";
      await h.controller.repullForHeight();
    } else if (change === "dispose") {
      h.controller.dispose();
    } else if (change === "retire") {
      h.push({ ...initial, toastId: "toast-2", toastSeq: 2, undoToken: "undo-token-toast-2" });
      h.clock.advance(9000);
    } else {
      h.push(released);
    }
    const before = h.reads.count;
    const snapshot = h.controller.inspect().toast;
    first.resolve({ surfaceEpoch: nextEpoch, toast: held });
    await flush();
    expect(h.reads.count).toBe(before);
    expect(h.requests).toHaveLength(2);
    expect(h.controller.inspect().toast).toEqual(snapshot);
    if (change === "retire") expect(h.controller.retainedViews()).toEqual([]);
    h.controller.dispose();
  },
);

it("a late failure from the previous epoch cannot dequeue a new epoch readback", async () => {
  const h = await setupAmbiguousHold();
  const oldRead = h.deferRead();
  h.push(held);
  h.push(held);
  const epoch = "33333333333333333333333333333333";
  h.authority.surfaceEpoch = epoch;
  await h.controller.repullForHeight();
  const before = h.reads.count;
  const currentRead = h.deferRead();
  h.push(held);
  oldRead.reject(new Error("obsolete readback failed"));
  await flush();
  expect(h.reads.count).toBe(before + 1);
  currentRead.resolve({ surfaceEpoch: epoch, toast: held });
  await flush();
  expect(h.reads.count).toBe(before + 1);
  expect(h.requests.map(({ action }) => action)).toEqual(["hold", "hold", "release"]);
  expect(h.controller.inspect()).toMatchObject({ toast: { revision: 2 }, pendingHoverAction: "release" });
  h.controller.dispose();
});
