// 离线回归（#212）：非零退场期间，superseded 与新一轮到达次序对重复提示的影响。
// 基于真实 ToastHost / ToastView / 控制器，只把客户端换成合成客户端，
// 用产品已有的受控时钟入口（now / setTimer）推进时间；退场时长走产品真实入口：
// 非零 = ToastHost 未强制减少动画时的 tokens.motion.panelMs，零 = forceReducedMotion。
// 指标在每个时间点从 DOM 实测：同轮可见卡数、撤销按钮数与可用性、空面上报次数。
import { act, cleanup, fireEvent, render } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";

import type { AutoFitToastClient } from "../ipc/m3a-auto-fit-client";
import type {
  AutoFitToastSnapshot,
  GetAutoFitToastStateResponse,
  OpenMainForUndoResponse,
  ReportToastSurfaceEmptyRequest,
  ReportToastSurfaceEmptyResponse,
  SetAutoFitToastHoldResponse,
  UndoAutoFitToastRequest,
  UndoAutoFitToastResponse,
} from "../ipc/m3a-auto-fit-shapes";
import { CONTRACT_VERSION } from "../ipc/types";
import { tokens } from "../../tokens";
import { ManualClock, flush } from "./test-clock";
import { ToastHost } from "./ToastHost";

afterEach(cleanup);

/** 样例时刻与产品退场时长：非零退场即面板动画时长 220ms（读 tokens，不写死在断言外）。 */
const ISSUED = 1760000001000;
const START = ISSUED + 1000;
const EXIT_MS = tokens.motion.panelMs;
const MID_EXIT_MS = 110;
const GAP_WITHIN_MS = 100;
const GAP_BEYOND_MS = 330;
const LATER_MS = 1000;

/** 合成客户端：只记录命令、按测试脚本投喂快照，空面报告回 hidden + null。 */
class SyntheticToastClient implements AutoFitToastClient {
  private handler: ((toast: AutoFitToastSnapshot) => void) | null = null;
  readonly emptyReports: ReportToastSurfaceEmptyRequest[] = [];
  readonly undoCalls: string[] = [];

  emit(toast: AutoFitToastSnapshot): void {
    this.handler?.(structuredClone(toast));
  }

  getToastState(): Promise<GetAutoFitToastStateResponse> {
    return Promise.resolve({ toast: null, surfaceEpoch: "11111111111111111111111111111111" });
  }

  onToastChanged(handler: (toast: AutoFitToastSnapshot) => void): Promise<() => void> {
    this.handler = handler;
    return Promise.resolve(() => {
      this.handler = null;
    });
  }

  undoToast(request: UndoAutoFitToastRequest): Promise<UndoAutoFitToastResponse> {
    this.undoCalls.push(request.toastId);
    return Promise.resolve({ result: "stale_state", toast: null });
  }

  setToastHold(): Promise<SetAutoFitToastHoldResponse> {
    return Promise.resolve({ result: "stale_state", toast: null });
  }

  openMainForUndo(): Promise<OpenMainForUndoResponse> {
    return Promise.resolve({ result: "stale_state", toast: null });
  }

  reportToastSurfaceEmpty(request: ReportToastSurfaceEmptyRequest): Promise<ReportToastSurfaceEmptyResponse> {
    this.emptyReports.push({ ...request });
    return Promise.resolve({ result: "hidden", toast: null });
  }
}

/** 第一轮（toast-1）：签发于 ISSUED，10000ms 寿命，820×640。 */
function roundOneShown(): AutoFitToastSnapshot {
  return {
    contractVersion: CONTRACT_VERSION,
    sessionId: "session-1",
    toastId: "toast-1",
    toastSeq: 1,
    undoToken: "undo-token-toast-1",
    revision: 1,
    phase: "shown",
    held: false,
    issuedAtMs: ISSUED,
    expiresAtMs: ISSUED + 10_000,
    affectedCount: 1,
    changedAtMs: ISSUED,
    fittedSize: { width: 820, height: 640 },
  };
}

/** 第一轮被取代：同轮修订 +1，与模拟后端 advance 的形状一致，截止时刻不变。 */
function roundOneSuperseded(changedAtMs: number): AutoFitToastSnapshot {
  return { ...roundOneShown(), revision: 2, phase: "superseded", changedAtMs };
}

/** 第二轮（toast-2）：在到达时刻签发，1280×900 便于按尺寸区分轮次。 */
function roundTwoShown(nowMs: number): AutoFitToastSnapshot {
  return {
    contractVersion: CONTRACT_VERSION,
    sessionId: "session-1",
    toastId: "toast-2",
    toastSeq: 2,
    undoToken: "undo-token-toast-2",
    revision: 1,
    phase: "shown",
    held: false,
    issuedAtMs: nowMs,
    expiresAtMs: nowMs + 10_000,
    affectedCount: 1,
    changedAtMs: nowMs,
    fittedSize: { width: 1280, height: 900 },
  };
}

interface SampleRow {
  scenario: string;
  exitMs: number;
  at: string;
  elapsedMs: number;
  roundOneCards: number;
  roundTwoCards: number;
  otherCards: number;
  totalCards: number;
  undoButtons: number;
  undoEnabled: number;
  leavingCards: number;
  visibilityFalse: number;
  emptyReports: number;
}

type ScenarioId = "A" | "B" | "C" | "C2";

interface ScenarioDef {
  id: ScenarioId;
  first: "superseded" | "newRound";
  gapMs: number;
}

/** A：superseded 先到、100ms 后新轮到（退场窗口内）；B：新轮先到、100ms 后 superseded 到（乱序迟到）；
 *  C：superseded 先到、330ms 后新轮到（超过退场时长）；C2：新轮先到、330ms 后 superseded 到。 */
const SCENARIOS: ScenarioDef[] = [
  { id: "A", first: "superseded", gapMs: GAP_WITHIN_MS },
  { id: "B", first: "newRound", gapMs: GAP_WITHIN_MS },
  { id: "C", first: "superseded", gapMs: GAP_BEYOND_MS },
  { id: "C2", first: "newRound", gapMs: GAP_BEYOND_MS },
];

/** 把一张 DOM 卡片归到轮次：尺寸文字区分当前卡，被取代保留卡只有文案，属于被取代的第一轮。 */
function cardRound(card: Element): "roundOne" | "roundTwo" | "other" {
  const text = card.textContent ?? "";
  if (text.includes("820 × 640")) {
    return "roundOne";
  }
  if (text.includes("1280 × 900")) {
    return "roundTwo";
  }
  if (card.getAttribute("data-phase") === "superseded") {
    return "roundOne";
  }
  return "other";
}

function sample(
  def: ScenarioDef,
  reducedMotion: boolean,
  clock: ManualClock,
  visibility: readonly boolean[],
  client: SyntheticToastClient,
  at: string,
): SampleRow {
  const cards = [...document.querySelectorAll(".toast-card")];
  const undoButtons = cards.flatMap((card) =>
    [...card.querySelectorAll("button")].filter((button) => button.textContent === "撤销"),
  );
  return {
    scenario: def.id,
    exitMs: reducedMotion ? 0 : EXIT_MS,
    at,
    elapsedMs: clock.nowMs - START,
    roundOneCards: cards.filter((card) => cardRound(card) === "roundOne").length,
    roundTwoCards: cards.filter((card) => cardRound(card) === "roundTwo").length,
    otherCards: cards.filter((card) => cardRound(card) === "other").length,
    totalCards: cards.length,
    undoButtons: undoButtons.length,
    undoEnabled: undoButtons.filter((button) => !(button as HTMLButtonElement).disabled).length,
    leavingCards: cards.filter((card) => card.getAttribute("data-leaving") === "true").length,
    visibilityFalse: visibility.filter((visible) => !visible).length,
    emptyReports: client.emptyReports.length,
  };
}

async function emit(client: SyntheticToastClient, toast: AutoFitToastSnapshot): Promise<void> {
  await act(async () => {
    client.emit(toast);
    await flush();
  });
}

async function advance(clock: ManualClock, ms: number): Promise<void> {
  await act(async () => {
    clock.advance(ms);
    await flush();
  });
}

async function runScenario(def: ScenarioDef, reducedMotion: boolean): Promise<SampleRow[]> {
  delete document.documentElement.dataset.motion;
  const clock = new ManualClock(START);
  const client = new SyntheticToastClient();
  const visibility: boolean[] = [];
  const view = render(
    <ToastHost
      client={client}
      now={clock.now}
      setTimer={clock.setTimer}
      forceReducedMotion={reducedMotion}
      reportSurfaceEmpty
      onVisibilityChange={(visible) => visibility.push(visible)}
    />,
  );
  await act(async () => {
    await flush();
  });
  const rows: SampleRow[] = [];
  const take = (at: string) => rows.push(sample(def, reducedMotion, clock, visibility, client, at));

  await emit(client, roundOneShown());
  take("round1-shown");

  const firstToast =
    def.first === "superseded" ? roundOneSuperseded(clock.nowMs) : roundTwoShown(clock.nowMs);
  await emit(client, firstToast);
  take("first+0");

  // 第二个事件到达前采样：不足退场时长时只到 gap；否则依次取退场中途、结束点与 gap 点。
  const checkpoints =
    def.gapMs <= MID_EXIT_MS ? [def.gapMs] : [MID_EXIT_MS, EXIT_MS, def.gapMs].filter((ms) => ms <= def.gapMs);
  let elapsedSinceFirst = 0;
  for (const checkpoint of checkpoints) {
    await advance(clock, checkpoint - elapsedSinceFirst);
    elapsedSinceFirst = checkpoint;
    take(`first+${checkpoint}`);
  }

  const secondToast =
    def.first === "superseded" ? roundTwoShown(clock.nowMs) : roundOneSuperseded(clock.nowMs);
  await emit(client, secondToast);
  take("second+0");

  await advance(clock, MID_EXIT_MS);
  take(`second+${MID_EXIT_MS}`);
  await advance(clock, LATER_MS - MID_EXIT_MS);
  take(`second+${LATER_MS}`);

  view.unmount();
  return rows;
}

/** 期望行紧凑元组：[时间点， 相对起始毫秒， 第一轮卡数， 第二轮卡数， 撤销按钮数， 启用数， 退场中卡数]；
 * 其余指标在全部场景实测恒定：总卡数=两轮之和、无其他卡、visibilityFalse=1（仅首次同步的空结果）、空面报告=0。 */
type ExpectedTuple = [at: string, elapsedMs: number, roundOne: number, roundTwo: number, undo: number, undoOn: number, leaving: number];

function expectedRows(def: ScenarioDef, reducedMotion: boolean, tuples: ExpectedTuple[]): SampleRow[] {
  return tuples.map(([at, elapsedMs, roundOneCards, roundTwoCards, undoButtons, undoEnabled, leavingCards]) => ({
    scenario: def.id,
    exitMs: reducedMotion ? 0 : EXIT_MS,
    at,
    elapsedMs,
    roundOneCards,
    roundTwoCards,
    otherCards: 0,
    totalCards: roundOneCards + roundTwoCards,
    undoButtons,
    undoEnabled,
    leavingCards,
    visibilityFalse: 1,
    emptyReports: 0,
  }));
}

const AFTER_SECOND: ExpectedTuple[] = [
  ["second+0", 0, 1, 1, 1, 1, 0],
  [`second+${MID_EXIT_MS}`, 0, 1, 1, 1, 1, 0],
  [`second+${LATER_MS}`, 0, 1, 1, 1, 1, 0],
];

/** 在基线元组上把相对第二事件的毫秒数补齐（第一事件到达时刻随场景而变）。 */
function withSecondElapsed(gapMs: number, tuples: ExpectedTuple[]): ExpectedTuple[] {
  return tuples.map(([at, , roundOne, roundTwo, undo, undoOn, leaving]) => {
    const extra = at === "second+0" ? 0 : Number(at.split("+")[1]);
    return [at, gapMs + extra, roundOne, roundTwo, undo, undoOn, leaving] as ExpectedTuple;
  });
}

function expectedFor(def: ScenarioDef, reducedMotion: boolean): SampleRow[] {
  const initial: ExpectedTuple = ["round1-shown", 0, 1, 0, 1, 1, 0];
  if (def.id === "A") {
    const during: ExpectedTuple[] = [
      ["first+0", 0, 1, 0, 0, 0, 0],
      [`first+${GAP_WITHIN_MS}`, GAP_WITHIN_MS, 1, 0, 0, 0, 0],
    ];
    return expectedRows(def, reducedMotion, [initial, ...during, ...withSecondElapsed(GAP_WITHIN_MS, AFTER_SECOND)]);
  }
  if (def.id === "B") {
    const both: ExpectedTuple[] = [
      ["first+0", 0, 1, 1, 1, 1, 0],
      [`first+${GAP_WITHIN_MS}`, GAP_WITHIN_MS, 1, 1, 1, 1, 0],
    ];
    return expectedRows(def, reducedMotion, [initial, ...both, ...withSecondElapsed(GAP_WITHIN_MS, AFTER_SECOND)]);
  }
  if (def.id === "C") {
    const during: ExpectedTuple[] = [
      ["first+0", 0, 1, 0, 0, 0, 0],
      [`first+${MID_EXIT_MS}`, MID_EXIT_MS, 1, 0, 0, 0, 0],
      [`first+${EXIT_MS}`, EXIT_MS, 1, 0, 0, 0, 0],
      [`first+${GAP_BEYOND_MS}`, GAP_BEYOND_MS, 1, 0, 0, 0, 0],
    ];
    return expectedRows(def, reducedMotion, [initial, ...during, ...withSecondElapsed(GAP_BEYOND_MS, AFTER_SECOND)]);
  }
  const both: ExpectedTuple[] = [
    ["first+0", 0, 1, 1, 1, 1, 0],
    [`first+${MID_EXIT_MS}`, MID_EXIT_MS, 1, 1, 1, 1, 0],
    [`first+${EXIT_MS}`, EXIT_MS, 1, 1, 1, 1, 0],
    [`first+${GAP_BEYOND_MS}`, GAP_BEYOND_MS, 1, 1, 1, 1, 0],
  ];
  return expectedRows(def, reducedMotion, [initial, ...both, ...withSecondElapsed(GAP_BEYOND_MS, AFTER_SECOND)]);
}

describe("非零退场期间重复提示离线回归（#212）", () => {
  it("产品退场时长入口为 220ms，非零模式取该值", () => {
    expect(EXIT_MS).toBe(220);
  });

  for (const def of SCENARIOS) {
    for (const reducedMotion of [false, true]) {
      it(`场景 ${def.id}（先到 ${def.first}，间隔 ${def.gapMs}ms，exitMs=${reducedMotion ? 0 : EXIT_MS}）时间点×指标表`, async () => {
        const rows = await runScenario(def, reducedMotion);
        expect(rows).toEqual(expectedFor(def, reducedMotion));
      });
    }
  }

  it("退场中途同一轮至多一张可见卡", async () => {
    const rows = await runScenario(SCENARIOS[0], false);
    expect(rows.every((row) => row.roundOneCards <= 1 && row.roundTwoCards <= 1)).toBe(true);
  });

  it("保留卡无撤销，新轮到达后唯一的撤销只针对新轮", async () => {
    const { client, clock, view } = await mountShown();
    await emit(client, roundOneSuperseded(clock.nowMs));
    expect(view.container.querySelectorAll(".toast-card")).toHaveLength(1);
    expect(view.queryByText("撤销")).toBeNull();
    await emit(client, roundTwoShown(clock.nowMs));
    await act(async () => {
      fireEvent.click(view.getByRole("button", { name: "撤销" }));
      await flush();
    });
    expect(client.undoCalls).toEqual(["toast-2"]);
  });

  it("保留卡在退场时长内到期时旧帧不再出现，空面只报一次", async () => {
    const { client, clock, view } = await mountShown();
    await advance(clock, 9000 - MID_EXIT_MS);
    await emit(client, roundOneSuperseded(clock.nowMs));
    expect(client.emptyReports).toHaveLength(0);
    await advance(clock, MID_EXIT_MS);
    expect(view.container.childElementCount).toBe(0);
    expect(client.emptyReports).toHaveLength(1);
    await advance(clock, EXIT_MS);
    expect(client.emptyReports).toHaveLength(1);
  });

  it("正常到期仍淡出，撤销立即禁用，退场结束才报空面", async () => {
    const { client, clock, view } = await mountShown();
    await advance(clock, 9000);
    expect(view.getByRole("status").dataset.leaving).toBe("true");
    expect(view.getByRole("button", { name: "撤销" }).hasAttribute("disabled")).toBe(true);
    await advance(clock, EXIT_MS - 1);
    expect(client.emptyReports).toHaveLength(0);
    await advance(clock, 1);
    expect(view.container.childElementCount).toBe(0);
    expect(client.emptyReports).toHaveLength(1);
  });

  it("另一轮保留卡不阻止当前卡淡出，也不提前报空面", async () => {
    const { client, clock, view } = await mountShown();
    await emit(client, { ...roundTwoShown(clock.nowMs), expiresAtMs: clock.nowMs + 1000 });
    await advance(clock, 1000);
    expect(view.container.querySelectorAll(".toast-card")).toHaveLength(2);
    expect(view.getByRole("status").dataset.leaving).toBe("true");
    await advance(clock, EXIT_MS);
    expect(view.container.querySelectorAll(".toast-card")).toHaveLength(1);
    expect(view.queryByRole("status")).toBeNull();
    expect(client.emptyReports).toHaveLength(0);
  });
});

async function mountShown() {
  delete document.documentElement.dataset.motion;
  const clock = new ManualClock(START);
  const client = new SyntheticToastClient();
  const view = render(
    <ToastHost client={client} now={clock.now} setTimer={clock.setTimer} reportSurfaceEmpty />,
  );
  await act(async () => {
    await flush();
  });
  await emit(client, roundOneShown());
  return { client, clock, view };
}
