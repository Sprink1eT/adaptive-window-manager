import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";

export function GroupsCard() {
  const [status, setStatus] = useState("starting");
  useEffect(() => {
    let generation = 0;
    let timer: number | undefined;
    async function refresh() {
      const current = ++generation;
      window.clearTimeout(timer);
      let result: string;
      try {
        result = await invoke<string>("group_availability");
      } catch {
        result = "unavailable";
      }
      if (current !== generation) return;
      setStatus(result);
      if (result === "starting") timer = window.setTimeout(refresh, 500);
    }
    void refresh();
    window.addEventListener("focus", refresh);
    return () => {
      generation++;
      window.clearTimeout(timer);
      window.removeEventListener("focus", refresh);
    };
  }, []);

  const cardClass =
    status === "conflict"
      ? "card card--caution"
      : status === "unavailable"
        ? "card card--attention"
        : "card";

  return (
    <section className={cardClass} aria-labelledby="groups-title">
      <div className="status-row">
        <span className="status-dot" data-status={status} aria-hidden="true" />
        <h2 id="groups-title" className="card-title">临时窗口组</h2>
      </div>
      {status === "ready" ? (
        <>
          <p className="card-body">
            在第一个窗口按 <kbd className="keycap">Ctrl + Alt + G</kbd>，再点击其他窗口或用 <kbd className="keycap">Alt + Tab</kbd> 加选。选中至少两个窗口后，按 <kbd className="keycap">Enter</kbd> 成组。
          </p>
          <p className="card-hint">
            <kbd className="keycap">Backspace</kbd> 撤回上一个，<kbd className="keycap">Esc</kbd> 取消。30 秒未加选或撤回会自动取消。
          </p>
          <div className="card-divider" aria-hidden="true" />
          <p className="card-body">点击贴边标签切换窗口，右键移出窗口或解散整组。组内切换默认使用 Ctrl + Alt + 句号或逗号。改键或解绑后，以保存的设置为准。</p>
          <p className="card-hint">最多同时保留 4 组。成组不会移动窗口，退出适窗后分组清空。</p>
        </>
      ) : (
        <p role="status" className={status === "starting" ? "card-hint" : "card-body"}>
          {status === "starting" ? "正在准备窗口分组…"
            : status === "conflict" ? "分组快捷键被占用。请检查 Ctrl + Alt + G 和已绑定的组内切换键，释放冲突的按键后重启适窗。"
            : "窗口分组暂不可用，请重启适窗。"}
        </p>
      )}
    </section>
  );
}
