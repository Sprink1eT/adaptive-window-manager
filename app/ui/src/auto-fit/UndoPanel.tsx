// 主窗的撤销处（#171）：撤销失败、停在 retry_required 时给“重试 / 放弃”，
// 走既有 v1 命令 retry_undo / abandon_undo（main 独占）。提示窗的“打开适窗”
// 由原生端打开并聚焦主窗，这个区块放在常规页最上方，打开即可见。
// 不显示失败窗口的标识或原因码原文（标题、路径同样不出现）。
import { useEffect, useState } from "react";

import type { UndoState } from "../ipc/types";
import { UNDO_PANEL_TEXT } from "./texts";
import type { MainUndoActions } from "./undo-actions";

export function UndoPanel({ actions }: { actions: MainUndoActions }) {
  const [undoState, setUndoState] = useState<UndoState | null>(null);
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState(false);

  useEffect(() => {
    let active = true;
    let unsubscribe: (() => void) | null = null;
    void (async () => {
      try {
        const stop = await actions.onUndoStateChanged((event) => {
          if (active) {
            setUndoState(event.undoState);
          }
        });
        if (!active) {
          stop();
          return;
        }
        unsubscribe = stop;
        const state = await actions.getUndoState();
        if (active) {
          setUndoState(state);
        }
      } catch {
        // 读不到撤销状态时不显示撤销处，不猜。
      }
    })();
    return () => {
      active = false;
      unsubscribe?.();
    };
  }, [actions]);

  if (undoState === null || (undoState.phase !== "retry_required" && undoState.phase !== "restoring")) {
    return null;
  }

  const run = (operation: () => Promise<{ undoState: UndoState }>) => {
    setBusy(true);
    setFailed(false);
    operation().then(
      (response) => {
        setUndoState(response.undoState);
        setBusy(false);
      },
      () => {
        setFailed(true);
        setBusy(false);
      },
    );
  };

  const restoring = undoState.phase === "restoring";
  return (
    <section id="undo" className="card card--attention" aria-labelledby="undo-panel-title">
      <h2 id="undo-panel-title" className="card-title">
        {UNDO_PANEL_TEXT.heading}
      </h2>
      <p className="card-body">{restoring ? UNDO_PANEL_TEXT.restoring : UNDO_PANEL_TEXT.body}</p>
      {failed && <p className="card-error">{UNDO_PANEL_TEXT.failedAction}</p>}
      <div className="button-row">
        <button
          type="button"
          className="button button--primary"
          disabled={busy || restoring}
          onClick={() => run(() => actions.retryUndo())}
        >
          {UNDO_PANEL_TEXT.retry}
        </button>
        <button
          type="button"
          className="button button--secondary"
          disabled={busy || restoring}
          onClick={() => run(() => actions.abandonUndo())}
        >
          {UNDO_PANEL_TEXT.abandon}
        </button>
      </div>
    </section>
  );
}
