import { previewMembers } from "../../tokens";
import { Icon } from "./Icon";
import { Landscape } from "./Landscape";
import type { AppId } from "./model";

export function memberColor(id: AppId) {
  const { light, dark } = previewMembers[id];
  return `light-dark(${light}, ${dark})`;
}

export function Tile({ id }: { id: AppId }) {
  return <span className="tile" aria-hidden="true" style={{ background: memberColor(id) }}/>;
}

export function Content({ id }: { id: AppId }) {
  if (id === "album") return <div className="album">
    <div className="photoHeading"><strong>旅途拾光</strong><span>3 张照片</span><Icon name="heart"/><Icon name="apps"/></div>
    <div className="photos">{(["mountain", "coast", "dusk"] as const).map((item, i) =>
      <div key={item}><Landscape scene={item}/>{["雪峰", "海风", "暮色"][i]}</div>)}</div>
  </div>;
  if (id === "notes") return <div className="notes">
    <strong>湖边的周末</strong><p>沿着东岸的小路出发，赶在第一班渡船前看日出。</p>
    <div>✓ 带上相机和备用电池</div><div>○ 寄一张手写明信片</div>
  </div>;
  return <div className="files">
    <strong>我的文档</strong>
    {["旅行照片", "周末计划", "读书摘录"].map((title, i) =>
      <div key={title}><Icon name="folder"/>{title}<span>6 月 {21 - i} 日</span></div>)}
  </div>;
}
