import { useState, type Dispatch } from "react";
import { Icon } from "./Icon";
import { formNames, screens, type Action, type Form, type Scene } from "./model";
import type { Frame, Size } from "./comfort";

function Pixels({ name, value, min, max, change }: {
  name: string; value: number; min: number; max: number; change: (n: number) => void;
}) {
  // 允许先清空再键入多位数。确认时一次更新几何，避免半个输入就重置撤销。
  const [draft, setDraft] = useState<string>();
  return <label>{name}
    <input type="number" min={min} max={max} step="1" value={draft ?? value}
      onChange={e => setDraft(e.target.value)}
      onKeyDown={e => {
        if (e.key === "Enter") e.currentTarget.blur();
        if (e.key === "Escape") setDraft(undefined);
      }}
      onBlur={e => {
        const n = e.currentTarget.valueAsNumber;
        const rounded = Math.max(min, Math.min(max, Math.round(n)));
        if (Number.isFinite(n) && rounded !== value) change(rounded);
        setDraft(undefined);
      }}/>
  </label>;
}

export function sizeText(size: Size) {
  return size.width + " × " + size.height;
}

export function Setup({ scene: s, send }: { scene: Scene; send: Dispatch<Action> }) {
  const [expanded, expand] = useState(false);
  const { area } = s;
  const { form, opening, layout } = s.windows[s.active];
  const screen = Object.entries(screens).find(([, preset]) =>
    preset.width === area.width && preset.height === area.height)?.[0];
  const display = (change: Partial<typeof area>) => send({ type: "display", area: { ...area, ...change } });
  const edit = (change: Partial<Frame>) => send({ type: "edit", frame: { ...opening, ...change } });
  return <section className="setup" aria-label="模拟条件">
    <div className="choices">
      <label>工作区
        <select value={screen ?? "自定义"} onChange={e => display(screens[e.target.value as keyof typeof screens])}>
          {Object.entries(screens).map(([name, size]) =>
            <option key={name} value={name}>{name} · {sizeText(size)}</option>)}
          {!screen && <option disabled value="自定义">{sizeText(area)}</option>}
        </select>
      </label>
      <label>缩放
        <select value={area.scale} onChange={e => display({ scale: Number(e.target.value) })}>
          {[100, 125, 150, 175, 200].map(scale => <option key={scale} value={scale}>{scale}%</option>)}
        </select>
      </label>
      <label>初始窗口
        <select value={form} onChange={e => send({ type: "form", form: e.target.value as Form })}>
          {formNames.map(name => <option key={name}>{name}</option>)}
          {form === "自定义" && <option disabled>自定义</option>}
        </select>
      </label>
      <button className="adjust" aria-expanded={expanded} aria-controls="geometry" onClick={() => expand(!expanded)}>
        <Icon name="settings" size={15}/>{expanded ? "收起" : "细调"}
      </button>
    </div>
    {layout && <div className="fileSettings">
      <label>侧栏
        <select value={layout.wide ? "wide" : "normal"} onChange={e =>
          send({ type: "layout", layout: { ...layout, wide: e.target.value === "wide" } })}>
          <option value="normal">常规</option><option value="wide">加宽</option>
        </select>
      </label>
      <div role="group" aria-label="提供给算法的信息">
        {[false, true].map(supplied =>
          <button key={String(supplied)} aria-pressed={supplied === layout.supplied}
            onClick={() => send({ type: "layout", layout: { ...layout, supplied } })}>
            {supplied ? "应用提供布局" : "仅看外框"}
          </button>)}
      </div>
    </div>}
    <div className={"geometry" + (expanded ? " open" : "")} id="geometry" onFocus={() => expand(true)}>
      <div>
        <Pixels name="工作区宽" value={area.width} min={640} max={7680} change={width => display({ width })}/>
        <Pixels name="工作区高" value={area.height} min={480} max={7680} change={height => display({ height })}/>
        <Pixels name="窗口宽" value={opening.width} min={160} max={area.width} change={width => edit({ width })}/>
        <Pixels name="窗口高" value={opening.height} min={100} max={area.height} change={height => edit({ height })}/>
        <Pixels name="左" value={opening.x} min={0} max={area.width - opening.width} change={x => edit({ x })}/>
        <Pixels name="上" value={opening.y} min={0} max={area.height - opening.height} change={y => edit({ y })}/>
      </div>
      <p>按物理像素设置打开时的外框。左、上相对工作区，改动会重置试调。</p>
    </div>
  </section>;
}
