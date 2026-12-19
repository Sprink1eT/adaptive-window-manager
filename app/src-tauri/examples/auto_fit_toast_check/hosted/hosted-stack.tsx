// 只装入临时托管夹具。实际 ToastHost/样式/见证，传输层是本页受控数据。
import { createRoot } from "react-dom/client";
import { ToastHost } from "./auto-fit/ToastHost";
import { measureToastStack } from "./auto-fit/toast-height-measure";
import { MockAutoFitBackend, sampleToast } from "./ipc/m3a-auto-fit-mock";
import type { AutoFitToastSnapshot } from "./ipc/m3a-auto-fit-shapes";
import type { AutoFitToastClient } from "./ipc/m3a-auto-fit-client";
import type { ReportToastSurfaceHeightRequest } from "./ipc/m3a-toast-height-shapes";
import "virtual:awm-theme.css";
import "./styles.css";
import "./hosted-stack.css";

type PhysicalClient = readonly [width: number, height: number, scale: number];
type Mark = readonly [string, string, number, number];
type Layout = {
  cards: Array<[number, number]>; dpr: number; viewport: [number, number];
  cardRects: Array<[number, number, number, number]>; naturalHeight: number | null;
  complete: boolean; separated: boolean; ancestorClipped: boolean; pendingHeight: boolean;
  pendingRevision: boolean; oldRevisionMatches: boolean; currentRevisionMatches: boolean;
  animating: boolean; armed?: boolean; buttonPoint: [number, number] | null; buttonHit: boolean;
};
type Geometry = Pick<Layout, "viewport" | "dpr" | "cardRects" | "naturalHeight">;
type ViewportSample = {
  inner: [number, number]; visual: Array<number | null> | null;
  dpr: number; elapsedMs: number; animating: boolean;
};
type PageResult = Geometry & {
  viewportTrace?: ViewportSample[];

  slots: Layout["cards"]; stable: boolean; animationSeen: boolean; reducedMotion: boolean; motionStylesDisabled: boolean; reportedHeight: number | null;
  reportCurrent: boolean; identityMatched: boolean; pendingHeight: boolean; pendingRevision: boolean;
  complete: boolean; separated: boolean; ancestorClipped: boolean; domButtonHit: boolean;
  buttonPoint: [number, number] | null; armed: boolean;
  revisionRejected: boolean; revisionSynced: boolean;
};
const scope = globalThis as typeof globalThis & {
  __awmHostedMode?: "pair" | "clip" | "revision";
  __awmHostedNaturalHeight?: number;
  __awmPrepareHostedLayout?: () => boolean;
  __awmHostedLayoutResult?: PageResult | "incomplete";
  __awmStartHostedLayout?: (client: PhysicalClient) => boolean;
  __awmToastStackCheck?: {
    measure(token: number, old: Mark, current: Mark): Layout | null;
    arm(token: number, old: Mark, current: Mark, limit: number, client: PhysicalClient): Layout | null;
    first(token: number, first: Mark): { match: boolean };
  };
};

const stamp = (shot: AutoFitToastSnapshot): Mark => [shot.sessionId, shot.toastId, shot.toastSeq, shot.revision];
const cards = () => [...document.querySelectorAll(".toast-stack > .toast-card")];
const frame = () => new Promise<void>((resolve) => requestAnimationFrame(() => resolve()));
const running = () => cards().some((card) =>
  card.getAnimations().some((animation) => animation.pending || animation.playState === "running"));

async function waitFor(condition: () => boolean) {
  const deadline = performance.now() + 4000;
  while (!condition()) {
    if (performance.now() >= deadline) throw new Error("fixture_condition");
    await frame();
  }
}

async function settle(count: number) {
  let seen = false;
  let last = "";
  let unchanged = 0;
  await waitFor(() => {
    const nodes = cards();
    const animating = running();
    seen ||= animating;
    const bounds = JSON.stringify(nodes.map((card) => card.getBoundingClientRect().toJSON()));
    unchanged = !animating && nodes.length === count && last === bounds ? unchanged + 1 : 0;
    last = bounds;
    return unchanged >= 3;
  });
  return seen;
}

export function armHostedPair(
  witness: Pick<NonNullable<typeof scope.__awmToastStackCheck>, "arm">,
  token: number, old: Mark, current: Mark, client: PhysicalClient,
) {
  return witness.arm(token, old, current, 1000, client);
}

async function run(nativeClientReady: Promise<PhysicalClient>): Promise<PageResult> {
  const mode = scope.__awmHostedMode;
  const witness = scope.__awmToastStackCheck;
  const node = document.getElementById("root");
  if (!node || !mode || !witness) throw new Error("fixture_entry");
  document.body.dataset.view = "toast";
  const preference = matchMedia("(prefers-reduced-motion: reduce)");
  const reducedMotion = preference.matches;
  const motionStylesDisabled = () => {
    if (preference.matches !== reducedMotion) throw new Error("fixture_motion_preference_changed");
    const targets = [...node.querySelectorAll(".toast-card, .readout, .button")];
    return cards().length > 0 && targets.every((element) => {
      const style = getComputedStyle(element);
      return style.animationName === "none" && style.transitionProperty === "none";
    });
  };
  const clockStart = performance.now();
  const sampleViewport = (): ViewportSample => {
    const v = window.visualViewport;
    return {
      inner: [innerWidth, innerHeight],
      visual: v == null ? null : [v.width, v.height, v.scale, v.offsetLeft, v.offsetTop]
        .map((value) => Number.isFinite(value) ? value : null),
      dpr: devicePixelRatio, elapsedMs: Math.round(performance.now() - clockStart),
      animating: running(),
    };
  };
  const now = Date.now();
  const old = { ...sampleToast(), sessionId: "hosted-layout", issuedAtMs: now, changedAtMs: now,
    expiresAtMs: now + 10_000, fittedSize: { width: 880, height: 620 } };
  const current = { ...old, toastId: "toast-2", toastSeq: 2, undoToken: "undo-token-toast-2",
    issuedAtMs: now + 1, changedAtMs: now + 1, expiresAtMs: now + 10_001 };
  const terminal = { ...old, phase: "superseded" as const, revision: old.revision + 1 };
  let publish: ((shot: AutoFitToastSnapshot) => void) | undefined;
  let report: ReportToastSurfaceHeightRequest | undefined;
  const client: AutoFitToastClient = {
    ...new MockAutoFitBackend({ schedule: null }).toastClient(),
    getToastState: async () => ({ toast: old, surfaceEpoch: "0123456789abcdef0123456789abcdef" }),
    onToastChanged: async (callback) => { publish = callback; return () => { publish = undefined; }; },
    // Captures a report only. No IPC, product service, or SetWindowPos is invoked.
    reportToastSurfaceHeight: async (value) => { report = value; return { result: "applied" }; },
    // 指针若恰在宿主下方，默认产品悬停也不会驱动本替身的修订。
    setToastHold: () => new Promise(() => undefined),
  };
  createRoot(node).render(<ToastHost client={client} reportSurfaceHeight now={() => now} />);
  await document.fonts.ready;
  await waitFor(() => cards().length === 1 && !!publish);
  await settle(1);
  await waitFor(() => report?.lastToastSeq === old.toastSeq);
  if (!witness.first(1, stamp(old)).match) throw new Error("fixture_first_witness");
  publish?.(terminal);
  publish?.(current);
  await waitFor(() => cards().length === 2);
  const pairInitial = sampleViewport();
  const pairAnimated = await settle(2);
  const pairSettled = sampleViewport();
  const stack = node.querySelector<HTMLElement>(".toast-stack");
  if (!stack) throw new Error("fixture_stack");
  const naturalHeight = measureToastStack(stack);
  if (naturalHeight === null || naturalHeight <= 0 || naturalHeight > 256) throw new Error("fixture_natural_height");
  await waitFor(() => report?.lastToastSeq === current.toastSeq &&
    report.lastRevision === current.revision && report.contentHeight === naturalHeight);
  scope.__awmHostedNaturalHeight = naturalHeight;
  // 只有原生读回实际尺寸及控制器比例后，才能继续布局取证和布防。
  const nativeClient = await nativeClientReady;
  await settle(2);
  if (mode === "clip") {
    document.body.dataset.hostedClip = "true";
    await settle(2);
  }
  let revisionRejected = false;
  let revisionSynced = false;
  let expected = current;
  if (mode === "revision") {
    expected = { ...current, revision: 2, held: true, expiresAtMs: current.issuedAtMs + 60_000 };
    const mismatch = armHostedPair(witness, 2, stamp(old), stamp(expected), nativeClient);
    revisionRejected = mismatch?.pendingRevision === true && mismatch.oldRevisionMatches && mismatch.armed === false;
    publish?.(expected);
    await waitFor(() => report?.lastRevision === expected.revision);
    await settle(2);
    revisionSynced = witness.measure(3, stamp(old), stamp(expected))?.currentRevisionMatches === true;
  }
  const gateSample = sampleViewport();
  const layout = armHostedPair(witness, 4, stamp(old), stamp(expected), nativeClient);
  if (!layout || !layout.cardRects || layout.naturalHeight !== naturalHeight) throw new Error("fixture_layout");
  return {
    viewportTrace: [pairInitial, pairSettled, gateSample],
    viewport: layout.viewport, dpr: layout.dpr, cardRects: layout.cardRects, slots: layout.cards, naturalHeight: layout.naturalHeight,
    stable: !layout.animating, animationSeen: pairAnimated, reducedMotion, motionStylesDisabled: motionStylesDisabled(),
    reportedHeight: report?.contentHeight ?? null,
    reportCurrent: report?.lastToastSeq === expected.toastSeq && report.lastRevision === expected.revision,
    identityMatched: layout.oldRevisionMatches && layout.currentRevisionMatches,
    pendingHeight: layout.pendingHeight, pendingRevision: layout.pendingRevision,
    complete: layout.complete, separated: layout.separated, ancestorClipped: layout.ancestorClipped,
    domButtonHit: layout.buttonHit, buttonPoint: layout.buttonPoint, armed: layout.armed === true,
    revisionRejected, revisionSynced,
  };
}

// 原生先启动取样，再以产品自然高定一次宿主大小。取样阶段不接收布防参数。
let confirmedClient: PhysicalClient | undefined;
let allowFinish: ((client: PhysicalClient) => void) | undefined;
scope.__awmPrepareHostedLayout = () => {
  if (allowFinish) return true;
  const nativeClientReady = new Promise<PhysicalClient>((resolve) => { allowFinish = resolve; });
  void run(nativeClientReady).then(
    (result) => { if (scope.__awmHostedLayoutResult !== "incomplete") scope.__awmHostedLayoutResult = result; },
    () => { scope.__awmHostedLayoutResult = "incomplete"; },
  );
  return true;
};

scope.__awmStartHostedLayout = (client) => {
  if (!allowFinish || scope.__awmHostedNaturalHeight === undefined || !client || client.length !== 3 ||
      !client.every((value) => Number.isFinite(value) && value > 0) ||
      !Number.isInteger(client[0]) || !Number.isInteger(client[1])) return false;
  if (confirmedClient) {
    if (!confirmedClient.every((value, axis) => value === client[axis])) {
      scope.__awmHostedLayoutResult = "incomplete";
    }
    return true;
  }
  confirmedClient = [...client];
  allowFinish(confirmedClient);
  return true;
};
