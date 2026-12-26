import type { CSSProperties } from "react";
import { Icon } from "./Icon";
import { Tile } from "./Sample";
import { fileGrid, fileLayout, type FileLayout } from "./model";
import type { Frame, Suggestion } from "./comfort";
import { sizeText } from "./Setup";

const folders = ["旅行照片", "周末计划", "读书摘录", "街头速写", "城市漫步", "灵感剪贴", "小城日记",
  "夏日光影", "家庭相册", "山谷来信", "旧车票", "收藏夹"];

// 先在模拟应用自己的坐标系排版，再按屏幕缩略。改变预览页宽度不会改变示例的行列。
export function FileWindow({ layout, zoom }: { layout: FileLayout; zoom: number }) {
  const { sidebar } = fileLayout(layout, 100);
  const { title, header, row, columns: [name, date, type, count] } = fileGrid;
  const style = {
    "--zoom": zoom, "--side": sidebar + "px", "--row": row + "px",
    "--tracks": `minmax(${name}px, 1fr) ${date}px ${type}px ${count}px`,
    "--minimum": fileGrid.columns.reduce((a, b) => a + b, 0) + "px",
  } as CSSProperties;
  return <div className="fileWindow" style={style}>
    <div className="fileTitle" style={{ height: title }}><Tile id="files"/>文件
      <Icon name="min" size={21}/><Icon name="max" size={21}/><Icon name="close" size={21}/>
    </div>
    <div className="fileBody">
      <div className="fileSide">
        <span>常用位置</span>
        <b><Icon name="folder" size={24}/>我的文档</b>
        <span>下载</span><span>图片</span><span>收藏</span>
      </div>
      <div className="fileTable">
        <div style={{ height: header }}><span>名称</span><span>修改日期</span><span>类型</span><span>项目数</span></div>
        {folders.map((label, i) => <div key={label}>
          <span><Icon name="folder" size={26}/>{label}</span>
          <span>6 月 {21 - i} 日</span><span>文件夹</span><span>{18 - i} 项</span>
        </div>)}
      </div>
    </div>
  </div>;
}

export function FileResult({ layout, scale, current, proposal }: {
  layout: FileLayout; scale: number; current: Frame; proposal: Suggestion | null;
}) {
  const { range, sidebar } = fileLayout(layout, scale);
  const { columns, title, header, row } = fileGrid;
  let x = sidebar;
  const shown = columns.filter(w => {
    x += w;
    return Math.ceil(x * scale / 100) <= current.width;
  }).length;
  const rows = Math.min(folders.length, Math.max(0, Math.floor((current.height * 100 / scale - title - header) / row)));
  const goal = proposal?.frame;
  const advice = !goal ? "暂无可用方案" : goal.width === current.width && goal.height === current.height
    ? (goal.x === current.x && goal.y === current.y ? "保持当前尺寸" : "只调整位置")
    : goal.height === current.height && goal.width > current.width
      ? "加宽 " + (goal.width - current.width) + " 像素，高度不变" : "建议 " + sizeText(goal);
  return <div className="fileResult" aria-live="polite">
    <span>横向 {shown} / {columns.length} 列 · 纵向 {rows} 行</span>
    <strong>{layout.supplied ? "结合布局" : "仅看外框"} · {advice}</strong>
    <details>
      <summary>判断依据</summary>
      <p>这是示例文件页自己的排版。侧栏、四列和至少六行需要 {sizeText(range.required)} 像素。
        名称列再留些余量、看全十到十二行是它偏好的范围，宽 {range.from.width}–{range.to.width}，
        高 {range.from.height}–{range.to.height} 像素。</p>
      <p>{layout.supplied ? "算法已收到该范围，只在这个示例中有效。" :
        "仅看外框时，算法不知道这些要求。这里列出行列供你对照。"}真实托盘目前只能比较外框。</p>
    </details>
  </div>;
}
