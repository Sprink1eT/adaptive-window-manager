describe("双卡布局身份见证", () => {
  it.each(["fifo", "height-repull"] as const)(
    "保留卡记录后端确认的修订 / %s",
    async (order) => {
      const clock = new ManualClock(ISSUED + 1000);
      const older = sampleToast();
      const superseded = {
        ...older, phase: "superseded" as const, revision: older.revision + 1, changedAtMs: clock.now(),
      };
      const current = {
        ...sampleToast(), toastId: "toast-2", toastSeq: 2, undoToken: "undo-token-toast-2",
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
      const witness = (globalThis as unknown as {
        __awmDiagnosticCardWitness: (nodes: Element[], marks: (readonly [string, string, number, number])[]) => number[][];
      }).__awmDiagnosticCardWitness;
      const slots = () => witness(
        [...document.querySelectorAll(".toast-stack > .toast-card")],
        [superseded, current].map((snapshot) =>
          [snapshot.sessionId, snapshot.toastId, snapshot.toastSeq, snapshot.revision] as const),
      ).map(([slot]) => slot);
      if (order === "height-repull") {
        await act(async () => { staleHeight?.(); });
        expect(slots()).toEqual([2, 1]);
      }
      await act(async () => { push?.(superseded); push?.(current); });
      expect(slots()).toEqual([0, 1]);
      expect(document.querySelectorAll(".toast-card button.button--primary:enabled")).toHaveLength(1);
    },
  );
});

