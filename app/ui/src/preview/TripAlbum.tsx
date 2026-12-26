import type { CSSProperties } from "react";
import { photos } from "./photos";
import { Icon } from "./Icon";

// 缩略图不因预览变形。第四张横跨两行，改用原位淡出、新位淡入，避免压过其他照片。
export function TripAlbum({ four, base }: { four: boolean; base: number }) {
  const { size, space, gap } = metrics(base);
  const style = { "--photo": size + "px", "--gutter": space + "px", "--gap": gap + "px" } as CSSProperties;
  function tile(i: number, duplicate = false) {
    const { art, name } = photos[i];
    const incoming = duplicate || i > 5;
    const x = incoming ? i % 4 + .14 : i % 3;
    const y = incoming ? Math.floor(i / 4) : Math.floor(i / 3);
    const move = four && i !== 3 ? [i % 4, Math.floor(i / 4)] : duplicate && four ? [3, 0] : [x, y];
    return <div key={duplicate ? "next" : i} className={"tripPhoto" + (incoming ? " extra" : i === 3 ? " swap" : "")}
      aria-hidden={incoming ? !four : i === 3 && four}
      style={{ transform: "translate(" + move[0] * (size + gap) + "px," + move[1] * (size * 2 / 3 + 39) + "px)" }}>
      {art}<span>{name}</span>
    </div>;
  }
  return <div className={"trip" + (four ? " four" : "")} style={style}>
    <div className="tripCaption"><strong>旅行相册</strong><span>8 张照片</span><Icon name="apps" size={14}/></div>
    <div className="tripGrid" aria-label={four ? "每行四张照片" : "每行三张照片"}>
      {photos.map((_, i) => tile(i))}{tile(3, true)}
    </div>
  </div>;
}

export function metrics(width: number) {
  const space = width >= 420 ? 19 : width >= 320 ? 14 : 11;
  const gap = width >= 420 ? 15 : width >= 320 ? 11 : 9;
  const size = (width - space * 2 - 2 * gap) / 3;
  return { space, gap, size, extra: Math.round(size + gap) };
}

export function Backdrop() {
  return <div className="tripBackdrop" aria-hidden="true">
    <div className="timerCard">
      <div className="groupTitle"><i className="tile"/>计时</div>
      <strong>24:59</strong><i/><i/>
    </div>
    <div className="safeCard">
      <div className="groupTitle"><Icon name="max" size={15}/><Icon name="close" size={15}/></div>
      <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.6">
        <rect x="5" y="10" width="14" height="11" rx="2"/><path d="M8 10V7a4 4 0 0 1 8 0v3"/>
      </svg>
    </div>
  </div>;
}
