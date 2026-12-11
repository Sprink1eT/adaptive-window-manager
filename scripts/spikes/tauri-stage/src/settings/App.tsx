import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Card, Segmented, SwitchRow, TitleBar } from "./widgets";

const STYLES = ["关闭", "简洁网格", "制图拟物"];
const SPEEDS = ["快速", "适中", "华丽"];
const MATERIALS = [["mica", "Mica"], ["acrylic", "Acrylic"]] as const;

export function App() {
  const [style, setStyle] = useState(2);
  const [speed, setSpeed] = useState(1);
  const [follow, setFollow] = useState(true);
  const [degrade, setDegrade] = useState(true);
  const [toast, setToast] = useState(false);
  const [material, setMaterial] = useState("mica");
  const pick = (kind: string) => {
    setMaterial(kind);
    void invoke("set_material", { kind });
  };
  return (
    <div className="window">
      <TitleBar title="设置" />
      <main className="content">
        <span className="caption">排布动画</span>
        <Card>
          <h2>排布动画</h2>
          <p>执行排布时，在屏幕上播放的过渡动画。</p>
          <div className="row"><span>动画风格</span><Segmented label="动画风格" options={STYLES} value={style} onChange={setStyle} /></div>
          <div className="row"><span>速度</span><Segmented label="速度" options={SPEEDS} value={speed} onChange={setSpeed} /></div>
          <SwitchRow label="跟随系统动画开关" checked={follow} onChange={setFollow} />
          <SwitchRow label="性能不足时自动降档" checked={degrade} onChange={setDegrade} />
          <SwitchRow label="排布完成后显示提示" checked={toast} onChange={setToast} />
        </Card>
        <span className="caption">窗口材质（预研用）</span>
        <div className="row" style={{ justifyContent: "flex-start" }}>
          {MATERIALS.map(([k, name]) => (
            <button key={k} className="btn" aria-pressed={material === k} onClick={() => pick(k)}>{name}</button>
          ))}
        </div>
      </main>
    </div>
  );
}
