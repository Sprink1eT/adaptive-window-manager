// 常规页的自动适配状态（#171，只读）：开 / 关 / 暂停 / 读不到 / 读取中。
// 开关的写入命令留到 M5，M3a 只在托盘切换，这里不放可点的开关。
import { useEffect, useState } from "react";

import type { AutoFitMainClient } from "../ipc/m3a-auto-fit-client";
import type { AutoFitSnapshot } from "../ipc/m3a-auto-fit-shapes";
import { STATUS_HINT, STATUS_TEXT, autoFitStatus } from "./texts";

/** 拉取与推送都按 (sessionId, stateVersion) 取新：同会话只接受更高版本，换会话以拉取为准。 */
function newer(current: AutoFitSnapshot | null, incoming: AutoFitSnapshot, fromPull: boolean): boolean {
  if (current === null) {
    return true;
  }
  if (incoming.sessionId !== current.sessionId) {
    return fromPull;
  }
  return fromPull ? incoming.stateVersion >= current.stateVersion : incoming.stateVersion > current.stateVersion;
}

export function AutoFitStatusCard({ client }: { client: AutoFitMainClient }) {
  const [snapshot, setSnapshot] = useState<AutoFitSnapshot | null>(null);
  const [available, setAvailable] = useState(true);

  useEffect(() => {
    setSnapshot(null);
    setAvailable(true);
    let active = true;
    let unsubscribe: (() => void) | null = null;
    const accept = (incoming: AutoFitSnapshot, fromPull: boolean) => {
      setSnapshot((current) => (newer(current, incoming, fromPull) ? incoming : current));
      setAvailable(true);
    };
    void (async () => {
      try {
        const stop = await client.onAutoFitStateChanged((state) => {
          if (active) {
            accept(state, false);
          }
        });
        if (!active) {
          stop();
          return;
        }
        unsubscribe = stop;
        const response = await client.getAutoFitState();
        if (active) {
          accept(response.autoFitState, true);
        }
      } catch {
        // 旧后端或命令未注册：安全降级为“读不到”，不猜开关值。
        if (active) {
          active = false;
          unsubscribe?.();
          unsubscribe = null;
          setAvailable(false);
        }
      }
    })();
    return () => {
      active = false;
      unsubscribe?.();
    };
  }, [client]);

  const status = autoFitStatus(snapshot, available);
  const text = STATUS_TEXT[status];
  const cardClass =
    status === "unavailable"
      ? "card card--attention"
      : status === "paused"
        ? "card card--caution"
        : "card";
  return (
    <section className={cardClass} aria-labelledby="auto-fit-status-title">
      <div className="status-row">
        <span className="status-dot" data-status={status} aria-hidden="true" />
        <h2 id="auto-fit-status-title" className="card-title">
          {text.title}
        </h2>
      </div>
      {text.detail !== "" && <p className="card-body">{text.detail}</p>}
      <p className="card-hint card-footer-hint">{STATUS_HINT}</p>
    </section>
  );
}
