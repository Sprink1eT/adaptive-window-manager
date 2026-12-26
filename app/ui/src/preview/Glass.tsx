import { lensChannels } from "../../tokens";

// 以两个正交的渐变表示横向、纵向的取样偏移。只折射控件下面的网页背景，
// 不截屏、不重画 DOM，也不需要图片、计时器或 WebGL 上下文。
export function GlassFilter() {
  // 偏移范围随控件而变。若改用默认用户坐标，百分比会参照这个零尺寸的 defs 容器。
  return <svg aria-hidden="true" className="lensFilter" width="0" height="0">
    <defs>
      <filter id="rim" x="0%" y="0%" width="100%" height="100%"
        primitiveUnits="objectBoundingBox" colorInterpolationFilters="sRGB">
        <feFlood x="0%" width="6%" floodColor={lensChannels.left} result="left"/>
        <feFlood x="94%" width="6%" floodColor={lensChannels.right} result="right"/>
        <feFlood y="0%" height="12%" floodColor={lensChannels.top} result="top"/>
        <feFlood y="88%" height="12%" floodColor={lensChannels.bottom} result="bottom"/>
        <feFlood floodColor={lensChannels.neutral} result="base"/>
        <feMerge>
          <feMergeNode in="base"/><feMergeNode in="left"/><feMergeNode in="right"/>
          <feMergeNode in="top"/><feMergeNode in="bottom"/>
        </feMerge>
        <feGaussianBlur stdDeviation=".025 .095" edgeMode="duplicate" result="field"/>
        <feDisplacementMap in="SourceGraphic" in2="field" scale=".08" xChannelSelector="R" yChannelSelector="G"/>
      </filter>
    </defs>
  </svg>;
}
