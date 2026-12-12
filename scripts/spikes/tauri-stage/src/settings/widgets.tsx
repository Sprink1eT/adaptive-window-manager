import { useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";

/** 自绘标题栏：整条可拖动；按钮带无障碍名。 */
export function TitleBar({ title }: { title: string }) {
  const win = getCurrentWindow();
  return (
    <div className="titlebar" data-tauri-drag-region>
      <h1 data-tauri-drag-region>{title}</h1>
      <div className="titlebar-buttons">
        <button className="title-btn" aria-label="最小化窗口" onClick={() => void win.minimize()}>–</button>
        <button className="title-btn danger" aria-label="关闭窗口" onClick={() => void win.close()}>✕</button>
      </div>
    </div>
  );
}

/** 胶囊分段控件：滑块位置由选中按钮的 offset 算出，用 CSS transition 做弹簧感。 */
export function Segmented({ label, options, value, onChange }: {
  label: string; options: string[]; value: number; onChange: (i: number) => void;
}) {
  const refs = useRef<(HTMLButtonElement | null)[]>([]);
  const [thumb, setThumb] = useState({ left: 0, width: 0 });
  useLayoutEffect(() => {
    const el = refs.current[value];
    if (el) setThumb({ left: el.offsetLeft, width: el.offsetWidth });
  }, [value]);
  return (
    <div className="segmented" role="radiogroup" aria-label={label}>
      <div className="thumb" style={thumb} />
      {options.map((o, i) => (
        <button key={o} ref={(el) => { refs.current[i] = el; }} role="radio" aria-checked={i === value} onClick={() => onChange(i)}>{o}</button>
      ))}
    </div>
  );
}

export function SwitchRow({ label, checked, onChange }: { label: string; checked: boolean; onChange: (v: boolean) => void }) {
  return (
    <div className="row">
      <span>{label}</span>
      <button className="switch" role="switch" aria-label={label} aria-checked={checked} onClick={() => onChange(!checked)} />
    </div>
  );
}

export function Card({ children }: { children: ReactNode }) {
  return <section className="card">{children}</section>;
}

export function Slider({ label, min, max, step, value, onChange }: {
  label: string; min: number; max: number; step: number; value: number; onChange: (v: number) => void;
}) {
  return (
    <span className="slider">
      <input type="range" aria-label={label} min={min} max={max} step={step} value={value} onChange={(e) => onChange(Number(e.target.value))} />
      <span className="slider-value">{Math.round(value * 100)}%</span>
    </span>
  );
}
