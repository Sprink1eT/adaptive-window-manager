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

