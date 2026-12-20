
describe("失败卡两次邀请的可信送达", () => {
  type Mark = readonly [string, string, number, number];
  const mark: Mark = ["failed-card-session", "current", 1, 3];
  type Role = "shown" | "failed";

  it("armSingle 失败原因只返回匿名布尔分项", async () => {
    await import("./diagnostic-card-witness");
    const { __awmToastStackCheck } = globalThis as unknown as {
      __awmToastStackCheck: { diagnoseSingle(mark: Mark, role: Role, client: number[], hostIdentity: boolean): Record<string, unknown> };
    };
    const result = __awmToastStackCheck.diagnoseSingle(
      ["failed-card-session", "current", 1, 3], "failed", [480, 83, 1.5], true,
    );
    expect(Object.keys(result).sort()).toEqual([
      "animating", "buttonComplete", "cardComplete", "clientMatched", "domHit",
      "hostIdentity", "revisionExact", "role", "sameRound",
    ]);
    expect(Object.values(result).every((value) => typeof value === "boolean")).toBe(true);
    expect(result.hostIdentity).toBe(true);
  });
  it("armSingle 失败时提供固定匿名 attempt 谓词", async () => {
    await import("./diagnostic-card-witness");
    const { __awmToastStackCheck } = globalThis as unknown as {
      __awmToastStackCheck: {
        diagnoseSingleAttempt(mark: Mark, role: Role, client: number[], hostIdentity: boolean): Record<string, unknown>;
      };
    };
    const result = __awmToastStackCheck.diagnoseSingleAttempt(
      ["failed-card-session", "current", 1, 3], "failed", [480, 83, 1.5], true,
    );
    expect(Object.keys(result).sort()).toEqual([
      "animating", "buttonComplete", "cardComplete", "cardCount", "clientMatch",
      "domHit", "hostIdentity", "nativeHit", "revision", "role", "sameRound",
      "uniqueButton",
    ]);
    expect(result.cardCount).toBe("zero");
    expect(result.nativeHit).toBe("unverified");
    expect(result.hostIdentity).toBe(true);
  });
  async function setup(role: Role) {
    const { bindDiagnosticCard } = await import("./diagnostic-card-witness");
    const bridge = (globalThis as unknown as {
      __awmToastStackCheck: {
        armSingle(token: number, mark: Mark, role: Role, limit: number, size: number[]): unknown;
        markDiagnosticPresentation(token: number): number | null;
        read(token: number): { downMs: number | null; upMs: number | null; invalid: boolean; dispatched?: boolean } | null;
      };
    }).__awmToastStackCheck;
    const { container, unmount } = render(
      <div className="toast-stack"><section className="toast-card" data-phase={role} style={{ opacity: 1 }}>
        <button className={role === "shown" ? "button--primary" : "button--secondary"} style={{ opacity: 1 }}>目标</button>
        <button>错按钮</button></section></div>,
    );
    const card = container.querySelector("section")!;
    const [button, wrong] = Array.from(card.querySelectorAll("button"));
    bindDiagnosticCard(card, mark);
    Object.defineProperty(card, "getAnimations", { value: () => [] });
    card.getBoundingClientRect = () => new DOMRect(0, 0, 320, 55);
    button.getBoundingClientRect = () => new DOMRect(220, 10, 90, 34);
    let hit: Element | null = button;
    const priorHit = Object.getOwnPropertyDescriptor(document, "elementFromPoint");
    const priorViewport = Object.getOwnPropertyDescriptor(window, "visualViewport");
    const priorScale = Object.getOwnPropertyDescriptor(window, "devicePixelRatio");
    Object.defineProperty(document, "elementFromPoint", { configurable: true, value: (x: number) => x < 200 ? card : hit });
    Object.defineProperty(window, "visualViewport", { configurable: true, value: {
      width: 320, height: 55, scale: 1, offsetLeft: 0, offsetTop: 0,
    } });
    Object.defineProperty(window, "devicePixelRatio", { configurable: true, value: 1.5 });
    const listeners = new Map<string, EventListener>();
    const add = document.addEventListener.bind(document) as (type: string, listener: EventListenerOrEventListenerObject, options?: AddEventListenerOptions) => void;
    const originalAdd = document.addEventListener;
    document.addEventListener = (type: string, listener: EventListenerOrEventListenerObject, options?: AddEventListenerOptions) => {
      if (typeof listener === "function") listeners.set(type, listener);
      add(type, listener, options);
    };
    let clock = 100;
    const perf = Object.getOwnPropertyDescriptor(performance, "now");
    Object.defineProperty(performance, "now", { configurable: true, value: () => clock });
    try {
      expect(bridge.armSingle(790, mark, role, 1000, [480,83,1.5])).toMatchObject({ token: 790 });
    } finally {
      document.addEventListener = originalAdd;
    }
    const event = (type: "pointerdown" | "pointerup" | "click", time: number, target: Element = button, isTrusted = true) =>
      listeners.get(type)?.({
        pointerId: 2, pointerType: "mouse", isPrimary: true, target, isTrusted,
        button: 0, buttons: type === "pointerdown" ? 1 : 0, clientX: 270, clientY: 25, timeStamp: time,
      } as unknown as Event);
    const close = () => {
      unmount();
      for (const [node, key, desc] of [
        [document, "elementFromPoint", priorHit], [window, "visualViewport", priorViewport],
        [window, "devicePixelRatio", priorScale], [performance, "now", perf],
      ] as const) {
        if (desc) Object.defineProperty(node, key, desc);
        else Reflect.deleteProperty(node, key);
      }
    };
    return { bridge, card, button, wrong, event, close,
      present(generation = 790) { clock = 120; return bridge.markDiagnosticPresentation(generation); },
      block() { hit = null; },
      newer() { bindDiagnosticCard(card, [mark[0], mark[1], mark[2], 4]); },
      receipt: () => bridge.read(790),
    };
  }

  it.each(["shown", "failed"] as const)("准确角色 %s 需要绘制后的同按钮按抬与派发", async (role) => {
    const t = await setup(role);
    try {
      expect(t.present()).toBe(790);
      t.event("pointerdown", 130);
      t.event("pointerup", 140);
      expect(t.receipt()?.dispatched).toBeUndefined();
      t.event("click", 150);
      expect(t.receipt()).toMatchObject({ invalid: false, dispatched: true, downMs: 30, upMs: 40 });
    } finally { t.close(); }
  });

  it.each(["old", "wrong", "missing-up", "covered", "clipped", "generation", "revised-failed", "untrusted", "other-card"] as const)(
    "拒绝失败卡缺证 %s", async (caseName) => {
      const t = await setup("failed");
      try {
        t.present(caseName === "generation" ? 789 : 790);
        if (caseName === "covered") t.block();
        if (caseName === "clipped") t.card.getBoundingClientRect = () => new DOMRect(0, 0, 320, 56);
        if (caseName === "revised-failed") t.newer();
        if (caseName === "other-card") t.card.parentElement!.append(t.card.cloneNode());
        t.event("pointerdown", caseName === "old" ? 119 : 130, caseName === "wrong" ? t.wrong : t.button, caseName !== "untrusted");
        if (caseName !== "missing-up") t.event("pointerup", 140);
        t.event("click", 150);
        expect(t.receipt()?.dispatched).not.toBe(true);
        expect(t.receipt()?.invalid).toBe(true);
      } finally { t.close(); }
    },
  );

  it("实际失败视图绑定精确修订，合法失败态悬停不会发 hold", async () => {
    const failure = { ...sampleToast(), phase: "undo_failed" as const, revision: 3, expiresAtMs: null,
      failureCategory: "window_closed" as const };
    let holds = 0;
    const base = new MockAutoFitBackend({ schedule: null }).toastClient();
    const client: AutoFitToastClient = {
      ...base,
      getToastState: async () => ({ toast: failure, surfaceEpoch: EPOCH }),
      setToastHold: async (request) => { holds++; return base.setToastHold(request); },
    };
    const result = render(<ToastHost client={client} forceReducedMotion now={() => ISSUED} />);
    await act(async () => { await flush(); });
    const card = result.container.querySelector(".toast-card[data-phase=failed]")!;
    expect(card).toBeTruthy();
    const button = card.querySelector("button.button--secondary")!;
    expect(button).toBeTruthy();
    await act(async () => {
      card.dispatchEvent(new MouseEvent("pointerover", { bubbles: true }));
      card.dispatchEvent(new MouseEvent("pointerout", { bubbles: true }));
      await flush();
    });
    expect(holds).toBe(0);
    // 真实 React ref 必须绑定失败快照，不能让替身提前写入标记。
    card.getBoundingClientRect = () => new DOMRect(0, 0, 200, 40);
    button.getBoundingClientRect = () => new DOMRect(140, 4, 50, 30);
    Object.defineProperty(card, "getAnimations", { value: () => [] });
    (card as HTMLElement).style.opacity = "1";
    (button as HTMLElement).style.opacity = "1";
    const hit = Object.getOwnPropertyDescriptor(document, "elementFromPoint");
    Object.defineProperty(document, "elementFromPoint", {
      configurable: true, value: (x: number) => x >= 140 ? button : card,
    });
    try {
      const bridge = (globalThis as unknown as { __awmToastStackCheck: {
        armSingle(token: number, mark: Mark, role: Role, limit: number, size: number[]): unknown;
      } }).__awmToastStackCheck;
      const target: Mark = [failure.sessionId, failure.toastId, failure.toastSeq, failure.revision];
      const client = [innerWidth * devicePixelRatio, innerHeight * devicePixelRatio, devicePixelRatio];
      expect(bridge.armSingle(791, target, "failed", 1000, client)).toMatchObject({ token: 791 });
      expect(bridge.armSingle(792, [target[0], target[1], target[2], 2], "failed", 1000, client)).toBeNull();
    } finally {
      if (hit) Object.defineProperty(document, "elementFromPoint", hit);
      else Reflect.deleteProperty(document, "elementFromPoint");
    }
  });
});
