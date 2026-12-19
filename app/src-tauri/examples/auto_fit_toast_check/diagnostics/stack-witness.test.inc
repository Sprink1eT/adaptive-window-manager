describe("双卡布局身份见证", () => {
  it.each(["fifo", "height-repull"] as const)(
    "保留卡记录后端确认的修订 / %s",
    async (order) => {
      const clock = new ManualClock(ISSUED + 1000);
      const older = { ...sampleToast(), sessionId: "stack-witness-" + order, revision: 2 };
      const superseded = {
        ...older, phase: "superseded" as const, revision: older.revision + 1, changedAtMs: clock.now(),
      };
      const current = {
        ...older, revision: 1, toastId: "toast-2", toastSeq: 2, undoToken: "undo-token-toast-2",
        issuedAtMs: clock.now(), changedAtMs: clock.now(), expiresAtMs: clock.now() + 10_000,
      };
      let latest = older;
      let push: ((toast: AutoFitToastSnapshot) => void) | undefined;
      let staleHeight: (() => void) | undefined;
      const base = new MockAutoFitBackend({ schedule: null }).toastClient();
      const client: AutoFitToastClient = {
        ...base,
        getToastState: async () => ({ toast: latest, surfaceEpoch: EPOCH }),
        onToastChanged: async (callback) => {
          push = callback;
          return () => { push = undefined; };
        },
        reportToastSurfaceHeight: async (request) => {
          if (request.lastToastSeq === 1) {
            return new Promise((resolve) => { staleHeight = () => resolve({ result: "stale_state" }); });
          }
          return { result: "applied" };
        },
      };
      await act(async () => {
        render(<ToastHost client={client} reportSurfaceHeight requestFrame={immediateFrame}
          measureStack={fakeMeasure} forceReducedMotion now={clock.now} setTimer={clock.setTimer} />);
      });
      expect(staleHeight).toBeTypeOf("function");
      latest = current;
      type Mark = readonly [string, string, number, number];
      const witness = (globalThis as unknown as {
        __awmToastStackCheck: {
          slots(nodes: Element[], marks: Mark[]): number[][];
          terminalSeen(mark: Mark): boolean;
          first(token: number, mark: Mark): { token: number; match: boolean };
        };
      }).__awmToastStackCheck;
      const mark = (snapshot: AutoFitToastSnapshot): Mark =>
        [snapshot.sessionId, snapshot.toastId, snapshot.toastSeq, snapshot.revision];
      expect(witness.first(10, mark(older))).toEqual({ token: 10, match: true });
      expect(witness.first(10, mark({ ...older, revision: 1 })).match).toBe(false);
      const slots = (old = older, next = current) => witness.slots(
        [...document.querySelectorAll(".toast-stack > .toast-card")],
        [mark(old), mark(next)],
      ).map(([slot]) => slot);
      if (order === "height-repull") {
        await act(async () => { staleHeight?.(); });
        expect(slots()).toEqual([0, 1]);
        expect(witness.terminalSeen(mark(older))).toBe(false);
        await act(async () => {
          push?.({ ...superseded, sessionId: "wrong-session" });
          push?.({ ...superseded, revision: 1 });
        });
        expect(witness.terminalSeen(mark(older))).toBe(false);
      }
      await act(async () => { push?.(superseded); push?.(current); });
      expect(slots()).toEqual([0, 1]);
      expect(witness.terminalSeen(mark(older))).toBe(true);
      expect(slots({ ...older, sessionId: "wrong-session" })).toEqual([2, 1]);
      expect(slots({ ...older, revision: 1 })).toEqual([2, 1]);
      expect(slots(superseded)).toEqual([2, 1]);
      expect(slots(older, { ...current, revision: current.revision + 1 })).toEqual([0, 2]);
      expect(document.querySelectorAll(".toast-card button.button--primary:enabled")).toHaveLength(1);
      const advanceTo = (time: number) => act(async () => { clock.advance(time - clock.now()); });
      const expiry = older.expiresAtMs!;
      await advanceTo(expiry - 1);
      await act(async () => { push?.(superseded); });
      expect(slots()).toEqual([0, 1]);
      await advanceTo(expiry);
      await act(async () => { push?.(superseded); push?.({ ...older, revision: 1 }); });
      expect(slots()).toEqual([1]);
    },
  );
});

it("首卡见证要求同轮无动画且完整落在实测客户区", async () => {
  const { bindDiagnosticCard } = await import("./diagnostic-card-witness");
  type Mark = readonly [string, string, number, number];
  const mark: Mark = ["single", "first", 1, 3];
  const bridge = (globalThis as unknown as {
    __awmToastStackCheck: {
      firstReady(token: number, mark: Mark, client: [number, number, number]): unknown;
    };
  }).__awmToastStackCheck;
  const { container, unmount } = render(
    <div className="toast-stack"><section className="toast-card" data-phase="shown" style={{ opacity: 1 }} /></div>,
  );
  const card = container.querySelector(".toast-card")!;
  bindDiagnosticCard(card, mark);
  let animating = false;
  let height = 50;
  let hit: Element | null = card;
  Object.defineProperty(card, "getAnimations", {
    value: () => animating ? [{ playState: "running", pending: false }] : [],
  });
  card.getBoundingClientRect = () => new DOMRect(10, 1, 300, height);
  const hitTest = Object.getOwnPropertyDescriptor(document, "elementFromPoint");
  const viewport = Object.getOwnPropertyDescriptor(window, "visualViewport");
  Object.defineProperty(document, "elementFromPoint", { configurable: true, value: () => hit });
  Object.defineProperty(window, "visualViewport", {
    configurable: true, value: { width: 320, height: 55, scale: 1, offsetLeft: 0, offsetTop: 0 },
  });
  try {
    const sample = (expected = mark) => bridge.firstReady(21, expected, [320, 55, 1]);
    expect(sample()).toEqual({ token: 21, cardRect: [10, 1, 310, 51] });
    expect(sample(["wrong-session", "first", 1, 3])).toBeNull();
    expect(sample(["single", "first", 1, 2])).toBeNull();
    animating = true;
    expect(sample()).toBeNull();
    animating = false;
    height = 54.125;
    expect(sample()).toBeNull();
    height = 50;
    hit = null;
    expect(sample()).toBeNull();
    unmount();
    expect(sample()).toBeNull();
  } finally {
    for (const [target, name, descriptor] of [
      [document, "elementFromPoint", hitTest], [window, "visualViewport", viewport],
    ] as const) {
      if (descriptor) Object.defineProperty(target, name, descriptor);
      else Reflect.deleteProperty(target, name);
    }
  }
});


describe("双卡按钮可信回执", () => {
  type Mark = readonly [string, string, number, number];
  const older: Mark = ["click-session", "old", 1, 1];
  const current: Mark = ["click-session", "current", 2, 2];

  async function armReceipt(mockPresented = true, clientAtArm?: [number, number, number]) {
    const physicalClient = (): [number, number, number] => [
      Math.ceil((window.visualViewport?.width ?? innerWidth) * devicePixelRatio),
      Math.ceil((window.visualViewport?.height ?? innerHeight) * devicePixelRatio),
      devicePixelRatio,
    ];
    const { bindDiagnosticCard } = await import("./diagnostic-card-witness");
    const bridge = (globalThis as unknown as {
      __awmToastStackCheck: {
        arm(token: number, old: Mark, current: Mark, limitMs: number, client?: [number, number, number]): {
          armed?: boolean; pendingHeight?: boolean; complete?: boolean; cards?: number[][];
          pendingRevision?: boolean; oldRevisionMatches?: boolean; currentRevisionMatches?: boolean;
          viewport?: number[]; naturalHeight?: number | null; animating?: boolean; ancestorClipped?: boolean;
        } | null;
        markDiagnosticPresentation(token: number): number | null;
        read(token: number): { downMs: number | null; upMs: number | null; invalid: boolean } | null;
      };
    }).__awmToastStackCheck;
    const { container, unmount } = render(
      <div className="toast-stack">
        <section className="toast-card" data-phase="superseded" style={{ opacity: 1 }}>
          <button>上一轮对照</button>
        </section>
        <section className="toast-card" data-phase="shown" style={{ opacity: 1 }}>
          <span>卡片正文</span><button className="button--primary" style={{ opacity: 1 }}>撤销</button>
        </section>
      </div>,
    );
    const [oldCard, currentCard] = container.querySelectorAll(".toast-card");
    const button = currentCard.querySelector("button")!;
    const oldButton = oldCard.querySelector("button")!;
    const text = currentCard.querySelector("span")!;
    bindDiagnosticCard(oldCard, older);
    bindDiagnosticCard(currentCard, current);
    for (const card of [oldCard, currentCard]) {
      Object.defineProperty(card, "getAnimations", { configurable: true, value: () => [] });
    }
    oldCard.getBoundingClientRect = () => new DOMRect(10, 10, 100, 20);
    currentCard.getBoundingClientRect = () => new DOMRect(10, 35, 100, 25);
    button.getBoundingClientRect = () => new DOMRect(65, 37, 40, 20);
    const originalHitTest = Object.getOwnPropertyDescriptor(document, "elementFromPoint");
    Object.defineProperty(document, "elementFromPoint", {
      configurable: true, value: (x: number, y: number) =>
        y <= 30 ? oldButton : y < 35 ? null : x >= 65 ? button : text,
    });
    // jsdom 不能生成 isTrusted 事件。捕获生产监听器后，直接喂受信事件形状与命中替身。
    const calls: Array<{ node: EventTarget; type: string; listener: EventListenerOrEventListenerObject }> = [];
    const original = EventTarget.prototype.addEventListener;
    EventTarget.prototype.addEventListener = function (type, listener, options) {
      if (listener !== null) calls.push({ node: this, type, listener });
      original.call(this, type, listener, options);
    };
    try {
      expect(bridge.arm(14, older, current, 1_000, clientAtArm ?? physicalClient())).toMatchObject({ armed: true });
    } finally {
      EventTarget.prototype.addEventListener = original;
    }
    if (mockPresented) expect(bridge.markDiagnosticPresentation(14)).toBe(14);
    const emit = (type: string, target: Node, x: number, dt = 10, y = 45, at = performance.now() + dt) => {
      const event = {
        target, clientX: x, clientY: y, timeStamp: at,
        isTrusted: true, pointerType: "mouse", isPrimary: true,
        button: 0, buttons: type === "pointerdown" ? 1 : 0, pointerId: 3,
      } as unknown as Event;
      for (const { node, type: registeredType, listener } of calls) {
        if (type === registeredType && (node === document || node === target)) {
          if (typeof listener === "function") listener.call(node, event);
          else listener.handleEvent(event);
        }
      }
    };
    const click = () => { emit("pointerdown", button, 85); emit("pointerup", button, 85, 20); };
    return {
      button, oldButton, text, emit, click,
      presented: (at?: number) => {
        const previous = Object.getOwnPropertyDescriptor(performance, "now");
        if (at !== undefined) Object.defineProperty(performance, "now", { configurable: true, value: () => at });
        try {
          return bridge.markDiagnosticPresentation(14);
        } finally {
          if (previous === undefined) Reflect.deleteProperty(performance, "now");
          else Object.defineProperty(performance, "now", previous);
        }
      },
      wrongGeneration: () => bridge.markDiagnosticPresentation(13),
      rearm: (client?: [number, number, number]) => bridge.arm(14, older, current, 1_000, client ?? physicalClient()),
      diagnosticGeometry: (height: number) => {
        oldCard.getBoundingClientRect = () => new DOMRect(10, 0, 100, 35);
        currentCard.getBoundingClientRect = () => new DOMRect(10, 37, 100, height);
        (oldCard as HTMLElement).style.height = "35px";
        (currentCard as HTMLElement).style.height = height + "px";
        (oldCard.parentElement as HTMLElement).style.rowGap = "2px";
      },
      clipStackAt: (height: number) => {
        const stack = oldCard.parentElement!;
        stack.style.overflow = "clip";
        stack.getBoundingClientRect = () => new DOMRect(0, 0, innerWidth, height);
      },
      animateCurrent: (running: boolean) => Object.defineProperty(currentCard, "getAnimations", {
        configurable: true, value: () => running ? [{ playState: "running", pending: false }] : [],
      }),
      oldRevision: (revision: number) => bindDiagnosticCard(oldCard, [older[0], older[1], older[2], revision]),
      clipByViewport: () => {
        currentCard.getBoundingClientRect = () => new DOMRect(10, 35, 100, innerHeight);
      },
      moveCurrentBottom: (bottom: number) => { currentCard.getBoundingClientRect = () => new DOMRect(10, 35, 100, bottom - 35); },
      restoreCurrentBounds: () => { currentCard.getBoundingClientRect = () => new DOMRect(10, 35, 100, 25); },
      clipOlder: () => { oldCard.getBoundingClientRect = () => new DOMRect(-10, 10, 100, 20); },
      removeOlder: () => oldCard.remove(),
      swap: () => oldCard.before(currentCard),
      mark: (revision: number) => bindDiagnosticCard(currentCard, ["click-session", "current", 2, revision]),
      bindOlderRound: () => bindDiagnosticCard(currentCard, older),
      phase: (phase: string) => currentCard.setAttribute("data-phase", phase),
      read: () => bridge.read(14),
      dispose: () => {
        unmount();
        if (originalHitTest === undefined) Reflect.deleteProperty(document, "elementFromPoint");
        else Object.defineProperty(document, "elementFromPoint", originalHitTest);
      },
    };
  }

  it.each([
    ["旧修订点击", (r: Awaited<ReturnType<typeof armReceipt>>) => { r.mark(1); r.click(); }],
    ["上一轮按钮点击", (r: Awaited<ReturnType<typeof armReceipt>>) => {
      r.emit("pointerdown", r.oldButton, 85, 10, 20);
      r.emit("pointerup", r.oldButton, 85, 20, 20);
    }],
    ["同一按钮被更新为上一轮身份", (r: Awaited<ReturnType<typeof armReceipt>>) => {
      r.bindOlderRound();
      r.click();
    }],
    ["按下时阶段不是 shown", (r: Awaited<ReturnType<typeof armReceipt>>) => {
      r.phase("superseded");
      r.click();
    }],
    ["抬起时阶段不是 shown", (r: Awaited<ReturnType<typeof armReceipt>>) => {
      r.emit("pointerdown", r.button, 85);
      r.phase("consumed");
      r.emit("pointerup", r.button, 85, 20);
    }],
    ["布防后旧卡消失", (r: Awaited<ReturnType<typeof armReceipt>>) => { r.removeOlder(); r.click(); }],
    ["布防后旧卡裁切", (r: Awaited<ReturnType<typeof armReceipt>>) => { r.clipOlder(); r.click(); }],
    ["布防后两卡互换", (r: Awaited<ReturnType<typeof armReceipt>>) => { r.swap(); r.click(); }],
    ["重复按下", (r: Awaited<ReturnType<typeof armReceipt>>) => {
      r.emit("pointerdown", r.button, 85);
      r.emit("pointerdown", r.button, 85, 15);
      r.emit("pointerup", r.button, 85, 20);
    }],
    ["卡正文按下后再点按钮", (r: Awaited<ReturnType<typeof armReceipt>>) => {
      r.emit("pointerdown", r.text, 35);
      r.emit("pointerup", r.text, 35);
      r.click();
    }],
    ["按钮按下后在外抬起", (r: Awaited<ReturnType<typeof armReceipt>>) => {
      r.emit("pointerdown", r.button, 85);
      r.emit("pointerup", r.text, 35);
    }],
  ] as const)("%s 会使本次布防失效", async (_, interact) => {
    const receipt = await armReceipt();
    try {
      interact(receipt);
      expect(receipt.read()?.invalid).toBe(true);
    } finally {
      receipt.dispose();
    }
  });

  it("布防后 5/15ms 的按抬不能计入 30ms 才呈现的邀请", async () => {
    const r = await armReceipt(false);
    try {
      const armed = performance.now();
      r.emit("pointerdown", r.button, 85, 5, 45, armed + 5);
      r.emit("pointerup", r.button, 85, 15, 45, armed + 15);
      r.presented(armed + 30);
      r.emit("pointerdown", r.button, 85, 35, 45, armed + 35);
      r.emit("pointerup", r.button, 85, 45, 45, armed + 45);
      // 已失效的布防不能用后续点击补证。
      expect(r.read()?.upMs).toBeNull();
    } finally {
      r.dispose();
    }
  });

  it.each([false, true])("拒绝排队旧按下和晚抬 / 呈现先于派发=%s", async (presentFirst) => {
    const r = await armReceipt(false);
    try {
      const armed = performance.now();
      if (presentFirst) r.presented();
      r.emit("pointerdown", r.button, 85, 0, 45, presentFirst ? armed - 0.1 : armed + 5);
      if (!presentFirst) r.presented();
      r.emit("pointerup", r.button, 85, 15);
      expect(r.read()?.invalid).toBe(true);
      expect(r.read()?.upMs).toBeNull();
    } finally {
      r.dispose();
    }
  });

  it("实际 DOM 布防回包区分视口过渡、持续裁切和身份互换", async () => {
    const r = await armReceipt();
    try {
      r.clipByViewport();
      expect(r.rearm()).toMatchObject({ armed: false, pendingHeight: true, complete: false });
      r.restoreCurrentBounds();
      expect(r.rearm()).toMatchObject({ armed: true, pendingHeight: false, complete: true });
      r.clipOlder();
      expect(r.rearm()).toMatchObject({ armed: false, pendingHeight: false, complete: false });
      r.swap();
      expect(r.rearm()?.cards?.map(([slot]) => slot)).toEqual([1, 0]);
    } finally {
      r.dispose();
    }
  });

  it("错代或已到期的绘制确认无法激活该代", async () => {
    const wrong = await armReceipt(false);
    try {
      expect(wrong.wrongGeneration()).toBeNull();
      expect(wrong.presented()).toBeNull();
      wrong.click();
      expect(wrong.read()?.upMs).toBeNull();
    } finally { wrong.dispose(); }
    const late = await armReceipt(false);
    try {
      expect(late.presented(performance.now() + 1_000)).toBeNull();
      late.click();
      expect(late.read()?.upMs).toBeNull();
    } finally { late.dispose(); }
  });

  it("150% 下用实际 CSS 视口和布局高度区分取整与真实裁切", async () => {
    const r = await armReceipt();
    const keys = ["innerHeight", "visualViewport", "devicePixelRatio"] as const;
    const restore = keys.map((key) => Object.getOwnPropertyDescriptor(globalThis, key));
    try {
      for (const [index, value] of [70, { width: innerWidth, height: 106 / 1.5, scale: 1, offsetLeft: 0, offsetTop: 0 }, 1.5].entries()) {
        Object.defineProperty(globalThis, keys[index], { configurable: true, value });
      }
      r.diagnosticGeometry(33.5);
      r.clipStackAt(106 / 1.5);
      r.animateCurrent(true);
      expect(r.rearm()).toMatchObject({ armed: false, animating: true, naturalHeight: 71 });
      r.animateCurrent(false);
      expect(r.rearm()).toMatchObject({
        armed: true, pendingHeight: false, complete: true, naturalHeight: 71,
        viewport: [innerWidth, 106 / 1.5],
      });
      r.diagnosticGeometry(34);
      r.clipStackAt(72);
      expect(r.rearm()).toMatchObject({ armed: false, pendingHeight: true, complete: false, ancestorClipped: false });
      r.clipStackAt(69.75);
      expect(r.rearm()).toMatchObject({ armed: false, pendingHeight: false, complete: false, ancestorClipped: true });
    } finally {
      keys.forEach((key, index) => {
        const previous = restore[index];
        if (previous === undefined) Reflect.deleteProperty(globalThis, key);
        else Object.defineProperty(globalThis, key, previous);
      });
      r.dispose();
    }
  });

  it.each([["106 裁去整数一像素", 106, 107 / 1.5, 107 / 1.5, false],
    ["106 裁去分数像素", 106, 107 / 1.5, 106.125 / 1.5, false],
    ["106 客户区完整", 106, 107 / 1.5, 106 / 1.5, true],
    ["105 实测尾差", 105, 70, 70.00000381469727, true],
    ["107 正常", 107, 107 / 1.5, 107 / 1.5, true]] as const)(
    "%s 根据独立物理客户区布防", async (_name, height, viewport, bottom, armed) => {
      const r = await armReceipt();
      const keys = ["innerHeight", "visualViewport", "devicePixelRatio"] as const;
      const previous = keys.map((key) => Object.getOwnPropertyDescriptor(globalThis, key));
      try {
        const values = [Math.floor(viewport), { width: innerWidth, height: viewport, scale: 1, offsetLeft: 0, offsetTop: 0 }, 1.5];
        keys.forEach((key, index) => Object.defineProperty(globalThis, key, { configurable: true, value: values[index] }));
        r.diagnosticGeometry(bottom - 37);
        expect(r.rearm([innerWidth * 1.5, height, 1.5])).toMatchObject({ armed });
      } finally {
        keys.forEach((key, index) => {
          const descriptor = previous[index];
          if (descriptor) Object.defineProperty(globalThis, key, descriptor);
          else Reflect.deleteProperty(globalThis, key);
        });
        r.dispose();
      }
    },
  );

  it("布防后客户区越界锁存，即使恢复也不能激活", async () => {
    const r = await armReceipt(false, [200, 60, 1]);
    try {
      r.moveCurrentBottom(61);
      expect(r.read()?.invalid).toBe(true);
      r.restoreCurrentBounds();
      expect(r.presented()).toBeNull();
    } finally { r.dispose(); }
  });

  it.each(["按下", "抬起"] as const)("%s时越过真实客户区不能补点", async (when) => {
    const r = await armReceipt(true, [200, 60, 1]);
    try {
      if (when === "按下") r.moveCurrentBottom(60.125);
      r.emit("pointerdown", r.button, 85);
      if (when === "抬起") r.moveCurrentBottom(60.125);
      r.emit("pointerup", r.button, 85, 20);
      r.restoreCurrentBounds();
      expect(r.read()).toMatchObject({ invalid: true, upMs: null });
    } finally { r.dispose(); }
  });

  it("新卡同轮修订滞后与旧卡修订错配给不同证据", async () => {
    const r = await armReceipt();
    try {
      r.mark(3);
      expect(r.rearm()).toMatchObject({ armed: false, pendingRevision: true, oldRevisionMatches: true, currentRevisionMatches: false });
      r.mark(2);
      r.oldRevision(4);
      expect(r.rearm()).toMatchObject({ armed: false, pendingRevision: false, oldRevisionMatches: false, currentRevisionMatches: true });
    } finally { r.dispose(); }
  });

  it.each(["原修订", "悬停在按下前推进", "悬停回包在按抬之间推进"] as const)(
    "%s 时同一按钮的一按一抬成对",
    async (scenario) => {
      const receipt = await armReceipt();
      try {
        if (scenario === "悬停在按下前推进") receipt.mark(3);
        receipt.emit("pointerdown", receipt.button, 85);
        if (scenario === "悬停回包在按抬之间推进") receipt.mark(3);
        receipt.emit("pointerup", receipt.button, 85, 20);
        expect(receipt.read()).toMatchObject({
          invalid: false, downMs: expect.any(Number), upMs: expect.any(Number),
          downRevision: scenario === "悬停在按下前推进" ? 3 : 2, downPhase: "shown",
        });
      } finally {
        receipt.dispose();
      }
    },
  );
});
