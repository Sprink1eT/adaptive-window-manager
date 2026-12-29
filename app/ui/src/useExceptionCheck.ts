import { useState } from "react";
import type { TauriIpcClient, TrayExceptionActions, TrayMode } from "./ipc/real";

type Policy = { mode: TrayMode; memory: string };
type Answer = { policy: Policy; value?: TrayExceptionActions | null };

function detail(scope: "本次" | "长期", option?: TrayExceptionActions["temporary"]) {
  switch (option) {
    case "add": return scope + "可添加例外。";
    case "restore": return scope + "可移除例外。";
    case "both": return scope + "可添加或移除例外。";
    case "inactive": return "全局适配开启后可用。";
    case "none": return "暂无可核实的" + scope + "操作。";
    case "unavailable": return "暂时无法核对" + scope + "例外。";
    default: return scope + "例外请重新核对。";
  }
}

// 核对需要临时枚举合格窗口。仅用户主动进入该页或点核对时读取，普通刷新只撤下结论。
export function useExceptionCheck(
  client: Pick<TauriIpcClient, "readTrayExceptionActions">, policy: Policy | null, blocked: boolean,
) {
  const [answer, setAnswer] = useState<Answer>();
  const current = answer?.policy === policy ? answer : undefined;
  const pending = !!current && current.value === undefined;
  const disabled = blocked || pending || !policy;
  function read() {
    if (disabled || !policy || document.hidden) return;
    const ticket = { policy };
    setAnswer(ticket);
    const receive = (value: TrayExceptionActions | null) => {
      if (document.hidden) return;
      setAnswer(previous => previous === ticket ? { policy, value } : previous);
    };
    void client.readTrayExceptionActions().then(receive, () => receive({
      temporary: "unavailable", persistent: "unavailable",
    }));
  }
  function describe(scope: "本次" | "长期") {
    if (blocked || pending) return "正在核对…";
    const result = current?.value;
    if (result === null) return "旧版本请在菜单中核对。";
    if (result && result.temporary !== "unavailable"
      && (policy?.mode === "global") === (result.temporary === "inactive")) {
      return detail(scope, "unavailable");
    }
    return detail(scope, scope === "本次" ? result?.temporary : result?.persistent);
  }
  return {
    pending, disabled, read, clear: () => setAnswer(undefined),
    temporary: describe("本次"), persistent: describe("长期"),
  };
}
