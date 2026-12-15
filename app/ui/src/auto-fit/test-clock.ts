// 测试用手动时钟（#171）：控制器与模拟后端共用同一时间线，定时器只在 advance 时触发。
export class ManualClock {
  nowMs: number;
  private timers: { at: number; callback: () => void; cancelled: boolean }[] = [];

  constructor(startMs: number) {
    this.nowMs = startMs;
  }

  now = (): number => this.nowMs;

  setTimer = (callback: () => void, delayMs: number): (() => void) => {
    const timer = { at: this.nowMs + delayMs, callback, cancelled: false };
    this.timers.push(timer);
    return () => {
      timer.cancelled = true;
    };
  };

  /** 推进时间并按到期先后触发定时器（含推进过程中新排的）。 */
  advance(ms: number): void {
    const target = this.nowMs + ms;
    for (;;) {
      const due = this.timers
        .filter((timer) => !timer.cancelled && timer.at <= target)
        .sort((a, b) => a.at - b.at)[0];
      if (due === undefined) {
        break;
      }
      due.cancelled = true;
      this.nowMs = Math.max(this.nowMs, due.at);
      due.callback();
    }
    this.nowMs = target;
  }
}

/** 等待所有已排队的微任务（模拟后端的命令响应走 Promise）。 */
export async function flush(): Promise<void> {
  for (let i = 0; i < 5; i += 1) {
    await Promise.resolve();
  }
}
