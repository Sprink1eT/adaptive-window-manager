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
import { useLayoutEffect, useRef, useState } from "react";

import type { IpcError, UndoState } from "../ipc/types";
import { UNDO_PANEL_TEXT } from "./texts";
import type { MainUndoActions } from "./undo-actions";

export function UndoPanel({ actions }: { actions: MainUndoActions }) {
  const [undoState, setUndoState] = useState<UndoState | null>(null);
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState(false);
  const current = useRef<{ pushCount: number; pull: () => void } | null>(null);

  useLayoutEffect(() => {
    // 每次订阅都有独立身份。即使切回同一个客户端，旧请求也不能回写或触发补拉。
    const source = {
      pushCount: 0,
      pull() {
        const seen = source.pushCount;
        actions.getUndoState().then(
          (state) => {
            if (current.current === source && source.pushCount === seen) {
              setUndoState(state);
            }
          },
          () => undefined,
        );
      },
    };
    current.current = source;
    setUndoState(null);
    setBusy(false);
    setFailed(false);
    let unsubscribe: (() => void) | null = null;
    void (async () => {
      try {
        const stop = await actions.onUndoStateChanged((event) => {
          if (current.current === source) {
            source.pushCount += 1;
            setFailed(false);
            setUndoState(event.undoState);
          }
        });
        if (current.current !== source) {
          stop();
          return;
        }
        unsubscribe = stop;
        source.pull();
      } catch {
        // 订阅失败：不显示撤销处，不猜。
      }
    })();
    return () => {
      current.current = null;
      unsubscribe?.();
    };
  }, [actions]);

  if (undoState === null || undoState.phase === "pending") {
    return null;
  }

  const run = (operation: () => Promise<{ undoState: UndoState }>) => {
    const source = current.current;
    if (!source) return;
    const seen = source.pushCount;
    setBusy(true);
    setFailed(false);
    operation().then(
      (response) => {
        if (current.current !== source) {
          return;
        }
        if (source.pushCount === seen) {
          setUndoState(response.undoState);
        }
        setBusy(false);
        source.pull();
      },
      (error: unknown) => {
        if (current.current !== source) {
          return;
        }
        setBusy(false);
        if (source.pushCount === seen) {
          const code = (error as IpcError | null)?.code;
          if (code === "undo_empty") {
            // 撤销历史已空，补拉失败时也不能沿用旧按钮。
            setUndoState(null);
          } else {
            setFailed(code !== "busy");
          }
        }
        source.pull();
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
        <div className="card-header">
          <h2 id="undo-panel-title" className="card-title">{UNDO_PANEL_TEXT.lastHeading}</h2>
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
        {failed && <p role="alert" className="card-error">{UNDO_PANEL_TEXT.failedAction}</p>}
      </section>
    );
  }

  const restoring = undoState.phase === "restoring";
  // restoring 是正常恢复过程，不用危险红框以免误导用户认为再次失败。
  return (
    <section
      id="undo"
      className={restoring ? "card card--busy" : "card card--attention"}
      aria-labelledby="undo-panel-title"
      aria-busy={restoring}
    >
      <div className="status-row">
        <span className="status-dot" data-status={restoring ? "busy" : "unavailable"} aria-hidden="true" />
        <h2 id="undo-panel-title" className="card-title">
          {restoring ? UNDO_PANEL_TEXT.restoringHeading : UNDO_PANEL_TEXT.heading}
        </h2>
      </div>
      <p className="card-body">{restoring ? UNDO_PANEL_TEXT.restoringBody : UNDO_PANEL_TEXT.body}</p>
      {failed && !restoring && <p role="alert" className="card-error">{UNDO_PANEL_TEXT.failedAction}</p>}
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
