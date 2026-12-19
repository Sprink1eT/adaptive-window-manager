import { describe, expect, it } from "vitest";
import { MockAutoFitBackend, sampleToast } from "../ipc/m3a-auto-fit-mock";
import { AutoFitToastController } from "./toast-controller";
import { ManualClock, flush } from "./test-clock";

const START = 1760000001000;
describe("失联失败卡清理的契约冲突", () => {
  it("关闭请求未送达且停止续租时仍需有失联兜底", async () => {
    const clock = new ManualClock(START + 1000);
    const backend = new MockAutoFitBackend({ nowMs: clock.now, schedule: clock.setTimer, initialToast: sampleToast() });
    const client = backend.toastClient();
    client.dismissToast = () => Promise.reject(new Error("transport"));
    const controller = new AutoFitToastController({ client, now: clock.now, setTimer: clock.setTimer, fadeMs: 0, onError: () => undefined });
    await controller.start();
    backend.setNextUndoOutcome("window_closed");
    controller.clickUndo();
    await flush();
    expect(controller.view().kind).toBe("failed");
    controller.dismissCurrent();
    await flush();
    expect(controller.view().kind).toBe("hidden");
    expect((await backend.toastClient().getToastState()).toast?.dismissed).not.toBe(true);
    expect(backend.fallbackDeadlineMs).toBe(START + 1000 + 65000);
    controller.dispose();
  });
});
