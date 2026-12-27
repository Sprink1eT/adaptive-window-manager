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

  return (
    <section className="card" aria-labelledby="groups-title">
      <h2 id="groups-title" className="card-title">临时窗口组</h2>
      {status === "ready" ? (
        <>
          <p className="card-body">在第一个窗口按 <strong>Ctrl + Alt + G</strong>，再点击其他窗口或用 Alt + Tab 加选。选中至少两个窗口后，按 Enter 成组。</p>
          <p className="card-hint">Backspace 撤回上一个，Esc 取消。30 秒未加选或撤回会自动取消。</p>
          <p className="card-body">点击贴边标签切换窗口，右键移出窗口或解散整组。组内切换默认使用 Ctrl + Alt + 句号或逗号。改键或解绑后，以保存的设置为准。</p>
          <p className="card-hint">最多同时保留 4 组。成组不会移动窗口，退出适窗后分组清空。</p>
        </>
      ) : (
        <p role="status" className="card-hint">{status === "starting" ? "正在准备窗口分组…"
          : status === "conflict" ? "分组快捷键被占用。请检查 Ctrl + Alt + G 和已绑定的组内切换键，释放冲突的按键后重启适窗。"
          : "窗口分组暂不可用，请重启适窗。"}</p>
      )}
    </section>
  );
}
