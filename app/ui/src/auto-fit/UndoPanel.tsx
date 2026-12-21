// 主窗的撤销处（#171、#286）：undo_last 只撤销最新一组，不绑定某条提示。
// 撤销失败、停在 retry_required 时给“重试 / 放弃”，
// 走既有 v1 命令 retry_undo / abandon_undo（main 独占）。提示窗的“打开适窗”
// 由原生端打开并聚焦主窗，这个区块放在常规页最上方，打开即可见。
// 不显示失败窗口的标识或原因码原文（标题、路径同样不出现）。
//
// 状态以后端推送为准（PR #180 审查 2）：
// - UndoState 没有版本号，命令响应与 ipc://undo-state-changed 可能乱序到达。
//   发出拉取或命令之后只要收到过推送，迟到的结果就作废，避免“恢复中”覆盖已到达的终态而卡住；
//   每次命令结束后再拉一次，以后端当前状态收尾。
// - restoring 是“正在撤销”（首次撤销与重试都可能进入），不是失败：标题与正文分开写，按钮暂不可点；
//   后端因恢复进行中回 busy 也不算失败。
import { useEffect, useRef, useState } from "react";

import type { IpcError, UndoState } from "../ipc/types";
import { UNDO_PANEL_TEXT } from "./texts";
import type { MainUndoActions } from "./undo-actions";

export function UndoPanel({ actions }: { actions: MainUndoActions }) {
  const [undoState, setUndoState] = useState<UndoState | null>(null);
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState(false);
  /** 收到推送的次数；结果到达时若此数已变，说明推送更新，结果作废。 */
  const pushCount = useRef(0);
  const mounted = useRef(true);

  /** 拉取当前状态，期间没有新推送才采用。 */
  const pull = useRef<() => void>(() => undefined);
  pull.current = () => {
    const seen = pushCount.current;
    actions.getUndoState().then(
      (state) => {
        if (mounted.current && pushCount.current === seen) {
          setUndoState(state);
        }
      },
      () => {
        // 读不到撤销状态时保持现状，不猜。
      },
    );
  };

  useEffect(() => {
    mounted.current = true;
    let unsubscribe: (() => void) | null = null;
    void (async () => {
      try {
        const stop = await actions.onUndoStateChanged((event) => {
          if (mounted.current) {
            pushCount.current += 1;
            setFailed(false);
            setUndoState(event.undoState);
          }
        });
        if (!mounted.current) {
          stop();
          return;
        }
        unsubscribe = stop;
        pull.current();
      } catch {
        // 订阅失败：不显示撤销处，不猜。
      }
    })();
    return () => {
      mounted.current = false;
      unsubscribe?.();
    };
  }, [actions]);

  if (undoState === null || undoState.phase === "pending") {
    return null;
  }

  const run = (operation: () => Promise<{ undoState: UndoState }>) => {
    const seen = pushCount.current;
    setBusy(true);
    setFailed(false);
    operation().then(
      (response) => {
        if (!mounted.current) {
          return;
        }
        if (pushCount.current === seen) {
          setUndoState(response.undoState);
        }
        setBusy(false);
        pull.current();
      },
      (error: unknown) => {
        if (!mounted.current) {
          return;
        }
        setBusy(false);
        if (pushCount.current === seen) {
          const code = (error as IpcError | null)?.code;
          if (code === "undo_empty") {
            // 撤销历史已空，补拉失败时也不能沿用旧按钮。
            setUndoState(null);
          } else {
            setFailed(code !== "busy");
          }
        }
        pull.current();
      },
    );
  };

  if (undoState.phase === "idle") {
    if (!undoState.canUndo || !actions.undoLast) {
      return null;
    }
    const undoLast = actions.undoLast.bind(actions);
    return (
      <section id="undo" className="card" aria-labelledby="undo-panel-title" aria-busy={busy}>
        <h2 id="undo-panel-title" className="card-title">{UNDO_PANEL_TEXT.lastHeading}</h2>
        {failed && <p className="card-error">{UNDO_PANEL_TEXT.failedAction}</p>}
        <div className="button-row">
          <button
            type="button"
            className="button button--primary"
            disabled={busy}
            onClick={(event) => {
              // 恢复可能比双击更快，第二下不能再撤下一组。键盘激活的 detail 为 0。
              if (event.detail <= 1) {
                run(undoLast);
              }
            }}
          >
            {UNDO_PANEL_TEXT.undoLast}
          </button>
        </div>
      </section>
    );
  }

  const restoring = undoState.phase === "restoring";
  return (
    <section id="undo" className="card card--attention" aria-labelledby="undo-panel-title" aria-busy={restoring}>
      <h2 id="undo-panel-title" className="card-title">
        {restoring ? UNDO_PANEL_TEXT.restoringHeading : UNDO_PANEL_TEXT.heading}
      </h2>
      <p className="card-body">{restoring ? UNDO_PANEL_TEXT.restoringBody : UNDO_PANEL_TEXT.body}</p>
      {failed && !restoring && <p className="card-error">{UNDO_PANEL_TEXT.failedAction}</p>}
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
