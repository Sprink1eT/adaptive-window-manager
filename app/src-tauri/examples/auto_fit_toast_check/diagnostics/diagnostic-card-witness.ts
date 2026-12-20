// 只进入验收示例的独立嵌入资产。
import { measureToastStack } from "./toast-height-measure";
type SnapshotMark = { sessionId: string; toastId: string; toastSeq: number; revision: number };
export type DiagnosticCardMark = readonly [string, string, number, number];
type Role = "shown" | "superseded" | "failed";
type Bound = { mark: DiagnosticCardMark; alias: number };

const rendered = new WeakMap<Element, Bound>();
let nextAlias = 0;
let terminal: DiagnosticCardMark | undefined;

export function diagnosticCardMark(snapshot: SnapshotMark): DiagnosticCardMark {
  return [snapshot.sessionId, snapshot.toastId, snapshot.toastSeq, snapshot.revision];
}

export function observeDiagnosticTerminal(snapshot: SnapshotMark & { phase: string }): void {
  if (snapshot.phase !== "superseded") return;
  const mark = diagnosticCardMark(snapshot);
  if (terminal === undefined || terminal[0] !== mark[0] ||
      mark[2] > terminal[2] || (sameRound(mark, terminal) && mark[3] > terminal[3])) {
    terminal = mark;
  }
}

export function bindDiagnosticCard(node: Element | null, mark: DiagnosticCardMark | undefined): void {
  if (node === null) return;
  if (mark === undefined) {
    rendered.delete(node);
  } else {
    rendered.set(node, { mark, alias: rendered.get(node)?.alias ?? ++nextAlias });
  }
}

function sameRound(first: DiagnosticCardMark, second: DiagnosticCardMark): boolean {
  return first[0] === second[0] && first[1] === second[1] && first[2] === second[2];
}

function witness(card: Element, mark: DiagnosticCardMark, role: Role): number {
  const bound = rendered.get(card);
  return bound !== undefined && card.getAttribute("data-phase") === role &&
    sameRound(bound.mark, mark) && bound.mark[3] === mark[3] ? bound.alias : 0;
}

function cards(): Element[] {
  return [...document.querySelectorAll(".toast-stack > .toast-card")];
}

function slots(nodes: Element[], expected: readonly DiagnosticCardMark[]): number[][] {
  return nodes.map((card) => {
    for (const [slot, mark] of expected.entries()) {
      const alias = witness(card, mark, slot === 0 ? "superseded" : "shown");
      if (alias !== 0) return [slot, alias];
    }
    return [2, 0];
  });
}

function center(rect: DOMRect): [number, number] {
  return [(rect.left + rect.right) / 2, (rect.top + rect.bottom) / 2];
}

const EDGE_EPSILON = 1e-3;
type Viewport = readonly [number, number];

function viewportSize(): Viewport {
  const viewport = window.visualViewport;
  // HWND 坐标换算以无平移的视口为原点。保留分数 CSS 像素。
  if (viewport?.scale === 1 && viewport.offsetLeft === 0 && viewport.offsetTop === 0 &&
      Number.isFinite(viewport.width) && viewport.width > 0 &&
      Number.isFinite(viewport.height) && viewport.height > 0) {
    return [viewport.width, viewport.height];
  }
  return viewport == null ? [innerWidth, innerHeight] : [0, 0];
}

function inside(start: number, end: number, low: number, high: number): boolean {
  return start >= low - EDGE_EPSILON && end <= high + EDGE_EPSILON;
}

function fitsWidth(bounds: DOMRect, width: number): boolean {
  return bounds.width > 0 && bounds.height > 0 && bounds.top >= -EDGE_EPSILON &&
    inside(bounds.left, bounds.right, 0, width);
}

function clippedByAncestor(node: Element, bounds: DOMRect): boolean {
  for (let parent = node.parentElement; parent !== null; parent = parent.parentElement) {
    const style = getComputedStyle(parent);
    const overflowX = style.overflowX || style.overflow;
    const overflowY = style.overflowY || style.overflow;
    const clips = (overflow: string) => ["auto", "scroll", "hidden", "clip"].includes(overflow);
    if (!clips(overflowX) && !clips(overflowY)) continue;
    const rect = parent.getBoundingClientRect();
    const left = rect.left + parent.clientLeft;
    const top = rect.top + parent.clientTop;
    // overflow: clip 不产生滚动条。由边框盒和边框宽度得出分数裁切边。
    const border = (value: string) => Number.parseFloat(value) || 0;
    const xFits = overflowX === "clip"
      ? inside(bounds.left, bounds.right, rect.left + border(style.borderLeftWidth), rect.right - border(style.borderRightWidth))
      : inside(bounds.left, bounds.right, left, left + parent.clientWidth);
    const yFits = overflowY === "clip"
      ? inside(bounds.top, bounds.bottom, rect.top + border(style.borderTopWidth), rect.bottom - border(style.borderBottomWidth))
      : inside(bounds.top, bounds.bottom, top, top + parent.clientHeight);
    if ((clips(overflowX) && !xFits) || (clips(overflowY) && !yFits)) return true;
  }
  return false;
}

function fullyVisible(node: Element, bounds: DOMRect, viewport: Viewport): boolean {
  return fitsWidth(bounds, viewport[0]) && bounds.bottom <= viewport[1] + EDGE_EPSILON &&
    !clippedByAncestor(node, bounds) && Number(getComputedStyle(node).opacity) === 1 &&
    node.contains(document.elementFromPoint(...center(bounds)));
}

function animating(node: Element): boolean {
  return node.getAnimations().some((animation) => animation.playState === "running" || animation.pending);
}

function edges({left, top, right, bottom}: DOMRect): [number, number, number, number] {
  return [left, top, right, bottom];
}

function measure(token: number, old: DiagnosticCardMark, current: DiagnosticCardMark) {
  const nodes = cards();
  if (nodes.length !== 2) return null;
  const animationRunning = nodes.some(animating);
  const [oldRect, currentRect] = nodes.map((node) => node.getBoundingClientRect());
  const button = nodes[1].querySelector("button.button--primary:enabled");
  const buttonRect = button?.getBoundingClientRect();
  const gap: [number, number] = [
    (Math.max(oldRect.left, currentRect.left) + Math.min(oldRect.right, currentRect.right)) / 2,
    (oldRect.bottom + currentRect.top) / 2,
  ];
  const witnesses = slots(nodes, [old, current]);
  const oldRevisionMatches = witnesses[0][0] === 0;
  const currentRevisionMatches = witnesses[1][0] === 1;
  const oldBound = rendered.get(nodes[0]);
  const bound = rendered.get(nodes[1]);
  const oldSameRound = oldBound !== undefined && sameRound(oldBound.mark, old);
  const currentSameRound = bound !== undefined && sameRound(bound.mark, current);
  const pendingRevision = currentSameRound && nodes[1].getAttribute("data-phase") === "shown" &&
    !currentRevisionMatches;
  if (pendingRevision) witnesses[1] = [1, bound.alias];
  const separated = oldRect.bottom < currentRect.top &&
    Math.max(oldRect.left, currentRect.left) < Math.min(oldRect.right, currentRect.right);
  const viewport = viewportSize();
  const rects = [oldRect, currentRect];
  const stack = nodes[0].parentElement;
  const naturalHeight = stack === null ? null : measureToastStack(stack);
  const ancestorClipped = rects.some((rect, index) => clippedByAncestor(nodes[index], rect));
  // 一旦确认存在视口以外的裁切，不能把它归为可重采的短视口。
  const pendingHeight = !ancestorClipped && separated && rects.every((rect) => fitsWidth(rect, viewport[0])) &&
    currentRect.bottom > viewport[1] + EDGE_EPSILON;
  return {
    token, cards: witnesses, pendingRevision, separated, pendingHeight, animating: animationRunning,
    oldSameRound, currentSameRound, oldRevisionMatches, currentRevisionMatches, ancestorClipped,
    terminalSeen: terminal !== undefined && sameRound(terminal, old) && terminal[3] > old[3],
    viewport, cardRects: rects.map(edges),
    naturalHeight, dpr: devicePixelRatio, gap,
    gapClear: separated && !nodes.some((node) => node.contains(document.elementFromPoint(...gap))),
    complete: fullyVisible(nodes[0], oldRect, viewport) && fullyVisible(nodes[1], currentRect, viewport),
    buttonHit: button !== null && buttonRect !== undefined && fullyVisible(button, buttonRect, viewport),
  };
}

type Receipt = {
  token: number;
  downMs: number | null;
  downRevision: number | null;
  downPhase: "shown" | "failed" | null;
  upMs: number | null;
  invalid: boolean;
  dispatched?: boolean;
  dispatchAfterDrawMs?: number;
};
let receipt: Receipt | undefined;
let listeners: AbortController | undefined;
let presentedAt: number | null = null;
let activateAfterDraw: ((generation: number) => number | null) | undefined;
let checkArmedLayout: (() => void) | undefined;
type PhysicalClient = readonly [number, number, number];

export type SingleDiagnostic = {
  sameRound: boolean;
  role: boolean;
  revisionExact: boolean;
  animating: boolean;
  cardComplete: boolean;
  buttonComplete: boolean;
  domHit: boolean;
  hostIdentity: boolean;
  clientMatched: boolean;
};

export type SingleAttemptDiagnostic = {
  cardCount: "zero" | "one" | "many";
  sameRound: boolean;
  role: boolean;
  revision: boolean;
  uniqueButton: boolean;
  animating: boolean;
  cardComplete: boolean;
  buttonComplete: boolean;
  clientMatch: boolean;
  domHit: boolean;
  nativeHit: "unverified";
  hostIdentity: boolean;
};

function cardEdgesInClient(cardRects: number[][], dpr: number, client: PhysicalClient): boolean {
  const [width, height, scale] = client;
  if (!Number.isFinite(width) || !Number.isFinite(height) || width <= 0 || height <= 0 ||
      !Number.isFinite(scale) || scale <= 0 || dpr !== scale) return false;
  // 与 Rust 一致，只留一次 f32 相对尾差的预算，上限为 1/4096 物理像素。
  const tail = (edge: number) => Math.min(Math.max(1, Math.abs(edge)) * 2 ** -23, 1 / 4096);
  const axis = (start: number, end: number, extent: number) =>
    Number.isFinite(start) && Number.isFinite(end) && start < end &&
    start >= -tail(start) && end <= extent + tail(end);
  return cardRects.every((edges) => {
    const [left, top, right, bottom] = edges.map((edge) => edge * scale);
    return axis(left, right, width) && axis(top, bottom, height);
  });
}

// Rust 仅在当前提示的绘制回执通过后调用。输入下界只取 WebView 的同一个单调时钟。
export function markDiagnosticPresentation(token: number): number | null {
  return activateAfterDraw?.(token) ?? null;
}

function arm(token: number, old: DiagnosticCardMark, current: DiagnosticCardMark, limitMs: number, client: PhysicalClient) {
  resetReceipt();
  const nodes = cards();
  const layout = measure(token, old, current);
  const button = nodes[1]?.querySelector("button.button--primary:enabled");
  if (layout === null) return { failure: "card_count" };
  if (layout.animating || layout.pendingHeight || layout.pendingRevision || layout.cards[0][0] !== 0 || layout.cards[1][0] !== 1 ||
      !layout.complete || !layout.separated || !layout.buttonHit || !button ||
      !client || !cardEdgesInClient(layout.cardRects, layout.dpr, client)) return { ...layout, armed: false };
  const livePair = () => {
    const live = measure(token, old, current);
    return live !== null && !live.animating && !live.pendingHeight && live.complete &&
      live.separated && live.buttonHit && cardEdgesInClient(live.cardRects, live.dpr, client) && live.cards[0][0] === 0 && live.cards[1][0] === 1 &&
      nodes[1]?.querySelector("button.button--primary:enabled") === button;
  };
  installReceipt(token, current, "shown", limitMs, nodes[1], button, livePair);
  return { ...layout, armed: true };
}

function resetReceipt() {
  listeners?.abort();
  receipt = undefined;
  presentedAt = null;
  activateAfterDraw = undefined;
  checkArmedLayout = undefined;
}

function installReceipt(token: number, current: DiagnosticCardMark, role: "shown" | "failed",
  limitMs: number, card: Element, button: Element, livePair: () => boolean, trustedClick = false) {
  const state: Receipt = { token, downMs: null, downRevision: null, downPhase: null, upMs: null, invalid: false };
  receipt = state;
  const abort = new AbortController();
  listeners = abort;
  const armedAt = performance.now();
  checkArmedLayout = () => {
    if (!state.invalid && state.upMs === null && !livePair()) state.invalid = true;
  };
  activateAfterDraw = (generation) => {
    const now = performance.now();
    if (generation !== token || state.invalid || presentedAt !== null ||
        !(now >= armedAt && now < armedAt + limitMs) || !livePair()) {
      state.invalid = true;
      return null;
    }
    presentedAt = now;
    return token;
  };
  let pointer: number | undefined;
  const accept = (event: PointerEvent, down: boolean) => {
    const mark = rendered.get(card)?.mark;
    const phase = card.getAttribute("data-phase");
    const elapsed = event.timeStamp - armedAt;
    const target = event.target;
    // 悬停回包可以在按下前或按抬之间推进修订，旧布防不能拒绝同一张仍在显示的卡。
    if (state.invalid || presentedAt === null || !(event.timeStamp > presentedAt) ||
        !livePair() ||
        mark === undefined || !sameRound(mark, current) || phase !== role ||
        (role === "failed" ? mark[3] !== current[3] : down && mark[3] < current[3]) || !button.isConnected || !card.contains(button) ||
        !event.isTrusted || event.pointerType !== "mouse" || !event.isPrimary ||
        event.button !== 0 || event.buttons !== (down ? 1 : 0) ||
        !(target instanceof Node && button.contains(target)) ||
        !button.contains(document.elementFromPoint(event.clientX, event.clientY)) ||
        !(elapsed > 0 && elapsed < limitMs)) {
      state.invalid = true;
      return;
    }
    if (down && pointer === undefined) {
      pointer = event.pointerId;
      state.downMs = elapsed;
      state.downRevision = mark[3];
      state.downPhase = phase;
    } else if (!down && pointer === event.pointerId && state.downMs !== null &&
               state.upMs === null && elapsed >= state.downMs) {
      state.upMs = elapsed;
    } else {
      state.invalid = true;
    }
  };
  // 捕获本场卡内按下及已开始配对的抬起，避免同一用户随后点对按钮时补出假回执。
  const options = { capture: true, signal: abort.signal };
  const hitsCard = (target: EventTarget | null) =>
    target instanceof Element && target.closest(".toast-stack > .toast-card") !== null;
  document.addEventListener("pointerdown", (event) => {
    if (event.isTrusted && (hitsCard(event.target) || pointer !== undefined)) accept(event, true);
  }, options);
  document.addEventListener("pointerup", (event) => {
    if (event.isTrusted && (hitsCard(event.target) || pointer !== undefined)) accept(event, false);
  }, options);
  document.addEventListener("pointercancel", (event) => {
    if (event.isTrusted && pointer !== undefined && event.pointerId === pointer) state.invalid = true;
  }, options);
  if (trustedClick) document.addEventListener("click", (event) => {
    if (!event.isTrusted || !hitsCard(event.target)) return;
    const elapsed = event.timeStamp - armedAt;
    if (state.invalid || presentedAt === null || state.upMs === null || state.dispatched || !livePair() ||
        !(elapsed >= state.upMs && elapsed < limitMs) || event.button !== 0 ||
        !(event.target instanceof Node && button.contains(event.target)) ||
        !button.contains(document.elementFromPoint(event.clientX, event.clientY))) {
      state.invalid = true;
      return;
    }
    state.dispatched = true;
    state.dispatchAfterDrawMs = event.timeStamp - presentedAt;
  }, options);
}

function armSingle(token: number, current: DiagnosticCardMark, role: "shown" | "failed",
  limitMs: number, client: PhysicalClient) {
  resetReceipt();
  const [card, ...others] = cards();
  if (!card || others.length !== 0 || !client || witness(card, current, role) === 0) return null;
  const selector = role === "shown" ? "button.button--primary:enabled" : "button.button--secondary:enabled";
  const button = card.querySelector(selector);
  if (!button || card.querySelectorAll(selector).length !== 1) return null;
  const live = () => {
    const nodes = cards();
    const mark = rendered.get(card)?.mark;
    if (nodes.length !== 1 || nodes[0] !== card || !mark || !sameRound(mark, current) ||
        mark[3] < current[3] || (role === "failed" && mark[3] !== current[3]) ||
        card.getAttribute("data-phase") !== role || card.querySelector(selector) !== button || animating(card)) return false;
    const viewport = viewportSize();
    const bounds = card.getBoundingClientRect();
    const buttonBounds = button.getBoundingClientRect();
    return viewport.every((extent, axis) => extent > 0 && Math.abs(extent * client[2] - client[axis]) <= 1) &&
      fullyVisible(card, bounds, viewport) && fullyVisible(button, buttonBounds, viewport) &&
      cardEdgesInClient([edges(bounds), edges(buttonBounds)], devicePixelRatio, client);
  };
  if (!live()) return null;
  installReceipt(token, current, role, limitMs, card, button, live, true);
  return { token, buttonPoint: center(button.getBoundingClientRect()) };
}

function diagnoseSingle(
  current: DiagnosticCardMark,
  role: "shown" | "failed",
  client: PhysicalClient,
  hostIdentity: boolean,
): SingleDiagnostic {
  const node = cards()[0];
  const mark = node === undefined ? undefined : rendered.get(node)?.mark;
  const button = node?.querySelector(role === "failed" ? "button.button--secondary:enabled" : "button.button--primary:enabled");
  const rect = node?.getBoundingClientRect();
  const buttonRect = button?.getBoundingClientRect();
  const viewport = viewportSize();
  return {
    sameRound: mark !== undefined && sameRound(mark, current),
    role: node?.getAttribute("data-phase") === role,
    revisionExact: mark?.[3] === current[3],
    animating: node === undefined || animating(node),
    cardComplete: node !== undefined && rect !== undefined && fullyVisible(node, rect, viewport),
    buttonComplete: node !== undefined && button !== null && buttonRect !== undefined &&
      fullyVisible(button, buttonRect, viewport),
    domHit: node !== undefined && button !== null && buttonRect !== undefined &&
      button.contains(document.elementFromPoint(...center(buttonRect))),
    // Native code supplies this anonymous ownership result after checking the HWND identity.
    hostIdentity,
    clientMatched: client.length === 3 && viewport.every((extent, axis) =>
      Number.isFinite(extent) && Math.abs(extent * client[2] - client[axis]) <= 1),
  };
}

function diagnoseSingleAttempt(
  current: DiagnosticCardMark,
  role: "shown" | "failed",
  client: PhysicalClient,
  hostIdentity: boolean,
): SingleAttemptDiagnostic {
  const nodes = cards();
  const node = nodes.length === 1 ? nodes[0] : undefined;
  const mark = node === undefined ? undefined : rendered.get(node)?.mark;
  const selector = role === "failed" ? "button.button--secondary:enabled" : "button.button--primary:enabled";
  const buttons = node === undefined ? [] : [...node.querySelectorAll(selector)];
  const button = buttons.length === 1 ? buttons[0] : undefined;
  const rect = node?.getBoundingClientRect();
  const buttonRect = button?.getBoundingClientRect();
  const viewport = viewportSize();
  const cardCount = nodes.length === 0 ? "zero" : nodes.length === 1 ? "one" : "many";
  return {
    cardCount,
    sameRound: mark !== undefined && sameRound(mark, current),
    role: node?.getAttribute("data-phase") === role,
    revision: mark?.[3] === current[3],
    uniqueButton: buttons.length === 1,
    animating: node !== undefined && animating(node),
    cardComplete: node !== undefined && rect !== undefined && fullyVisible(node, rect, viewport),
    buttonComplete: node !== undefined && button !== undefined && buttonRect !== undefined &&
      fullyVisible(button, buttonRect, viewport),
    clientMatch: client.length === 3 && viewport.every((extent, axis) =>
      Number.isFinite(extent) && Math.abs(extent * client[2] - client[axis]) <= 1),
    domHit: node !== undefined && button !== undefined && buttonRect !== undefined &&
      button.contains(document.elementFromPoint(...center(buttonRect))),
    // The browser cannot verify the native HWND hit without inventing a result.
    nativeHit: "unverified",
    hostIdentity,
  };
}

Object.defineProperty(globalThis, "__awmToastStackCheck", {
  value: {
    slots,
    terminalSeen: (old: DiagnosticCardMark) => terminal !== undefined && sameRound(terminal, old) && terminal[3] > old[3],
    first(token: number, expected: DiagnosticCardMark) {
      const nodes = cards();
      return { token, match: nodes.length === 1 && witness(nodes[0], expected, "shown") !== 0 };
    },
    firstReady(token: number, expected: DiagnosticCardMark, client: PhysicalClient) {
      const nodes = cards();
      if (!client || nodes.length !== 1 || witness(nodes[0], expected, "shown") === 0) return null;
      const card = nodes[0];
      const bounds = card.getBoundingClientRect();
      const viewport = viewportSize();
      const cardRect = edges(bounds);
      if (viewport.some((extent, axis) => !(extent > 0 && Math.abs(extent * client[2] - client[axis]) <= 1)) ||
          animating(card) || !fullyVisible(card, bounds, viewport) ||
          !cardEdgesInClient([cardRect], devicePixelRatio, client)) return null;
      return { token, cardRect };
    },
    measure,
    arm,
    armSingle,
    diagnoseSingle,
    diagnoseSingleAttempt,
    markDiagnosticPresentation,
    read(token: number) {
      if (receipt?.token !== token) return null;
      checkArmedLayout?.();
      return receipt;
    },
  },
});
