import type { Unsubscribe } from "./client";
import type { ContractViolation } from "./types";

/** 每个适配器独立保留订阅。主窗与提示窗只共享违规上报机制，不共享命令能力。 */
export class ContractEvents {
  private readonly violationHandlers = new Set<
    (violation: ContractViolation) => void
  >();

  protected notifyViolation(violation: ContractViolation): void {
    if (this.violationHandlers.size === 0) {
      console.warn("IPC 事件契约违规", violation);
    }
    for (const handler of this.violationHandlers) {
      try {
        handler(violation);
      } catch {
        // 单个订阅者抛错不能中断其余订阅者与 Tauri 事件回调。
      }
    }
  }

  async onContractViolation(
    handler: (violation: ContractViolation) => void,
  ): Promise<Unsubscribe> {
    this.violationHandlers.add(handler);
    return () => {
      this.violationHandlers.delete(handler);
    };
  }
}
