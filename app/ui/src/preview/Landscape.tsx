// 几何插画只用在模拟桌面和虚构相册，缩放时不需要读屏或请求图片。
import { useId } from "react";

type Scene = "mountain" | "coast" | "dusk" | "desk";
const hues = {
  mountain: ["sky", "sun", "mist", "lake", "spruce", "deep"],
  coast: ["cloud", "sunset", "rust", "lake", "pine", "deep"],
  dusk: ["violet", "cloud", "lilac", "violet", "spruce", "deep"],
  desk: ["mist", "cloud", "mist", "lake", "spruce", "deep"],
};

function Trees({ color }: {color: string}) {
  return <g fill={color}>{Array.from({ length: 30 }, (_, i) => {
    const x = i * 7;
    const h = 9 + (1 + Math.sin(i * 45)) * (32 - i);
    return <path key={x} transform={`translate(${x} ${302 + x * 0.4}) scale(${h / 40})`}
      d="M0 -40L-5 -24H-3L-8 -12H-5L-11 0H11L5 -12H8L3 -24H5Z"/>;
  })}</g>;
}

export function Landscape({ scene, banner = false }: { scene: Scene; banner?: boolean }) {
  const id = useId();
  const [sky, horizon, far, mid, near, land] = hues[scene].map(k => "var(--" + k + ")");
  const desk = scene === "desk";
  const coast = scene === "coast";
  const sunset = scene === "dusk";
  const sunX = desk ? 824 : coast ? 476 : sunset ? 400 : 620;
  return <svg className="landscape" aria-hidden="true" viewBox={banner ? "0 95 1000 385" : "0 0 1000 480"}
    preserveAspectRatio={banner ? "xMaxYMin slice" : desk ? "xMaxYMid slice" : "xMidYMid slice"}>
    <defs>
      <linearGradient id={id + "sky"} x2="0" y2="1">
        <stop stopColor={sky}/><stop offset="0.64" stopColor={horizon}/><stop offset="1" stopColor={mid}/>
      </linearGradient>
      <linearGradient id={id + "lake"} x2="0.12" y2="1">
        <stop stopColor={far}/><stop offset="1" stopColor={mid}/>
      </linearGradient>
      <radialGradient id={id + "sun"}>
        <stop stopColor="var(--sun)"/><stop offset="1" stopColor="var(--sun)" stopOpacity="0"/>
      </radialGradient>
    </defs>
    <rect width="1000" height="480" fill={`url(#${id}sky)`}/>
    <circle cx={sunX} cy={desk ? 143 : 170} r="200" fill={`url(#${id}sun)`}/>
    <circle cx={sunX} cy={desk ? 143 : 170} r={desk ? 38 : 55} fill="var(--sun)"/>
    <path fill="var(--pearl)" opacity=".38" d="M0 97L195 91 246 98 385 106 0 103M731 113L868 107 900 102 1000 98V117Z"/>
    {!coast && <>
      <path fill={far} d="M0 230L148 159 185 178 273 140 322 167 450 115 571 182 621 149 678 180 750 162 810 202 894 149 907 160 1000 120V370H0Z"/>
      <path fill={mid} opacity=".62" d="M0 151L70 175 106 166 155 193 230 192 313 239 466 208 555 235 670 192 812 240 881 205 910 209 1000 169V358H0Z"/>
      {scene === "mountain" && <>
        <path fill={near} d="M0 272L170 202 235 219 361 80 418 143 452 119 632 268 850 291 1000 240V326H0Z"/>
        <path fill="var(--ice)" d="M254 198L361 80 418 143 452 119 540 192 458 151 444 172 386 134 403 174 348 142 332 166 325 150Z"/>
      </>}
    </>}
    <path fill={near} opacity=".6" d="M0 194Q114 221 184 261T354 275L481 318H0ZM1000 191Q954 209 885 253L790 280 687 311H1000Z"/>
    <rect y="307" width="1000" height="173" fill={`url(#${id}lake)`}/>
    <path fill={horizon} opacity=".46" d="M0 307H1000L868 335 647 365 736 341 290 322 105 348Z"/>
    <g fill="var(--sun)" opacity=".65">
      {Array.from({ length: 22 }, (_, i) =>
        <rect key={i} x={sunX - 60 + 22 * Math.sin(i * 17)} y={309 + i * 6.4} rx="2" width={120 - i * 3.8} height={1 + i % 3}/>)}
    </g>
    {coast ? <>
      <path fill={land} d="M0 97L93 137 164 120 260 203 273 255 350 283 388 360 494 388 472 404 0 470Z"/>
      <path fill={far} d="M0 97L93 137 164 120 260 203 159 167 138 226 60 262 77 159Z"/>
      <path fill="var(--pearl)" d="M538 208V354H469Z M548 243V350H597Z"/>
      <path fill={land} d="M456 361H612L594 381H476Z"/>
    </> : <>
      <path fill={near} d="M0 245L116 290 193 311 243 323 367 339 262 351 0 388Z"/>
      <path fill={land} d="M0 298L119 338 228 383 342 409 308 418 461 480H0Z"/>
      <Trees color={land}/>
      <g transform="translate(1000 44) scale(-1 1)">
        <path fill={near} d="M0 280L76 320 187 363 325 394 520 436H0Z"/>
        <Trees color={near}/>
      </g>
      <path fill={land} d="M1000 386L868 431 781 451 714 480H1000Z"/>
    </>}
    {!banner && <path fill="none" stroke={near} strokeWidth={desk ? 1.5 : 4} strokeLinecap="round"
      d="M128 116q8 -1 13 6 6 -11 19 -10 M173 90q8 -1 12 5 6 -9 16 -9 M108 82q5 -1 9 4 5 -7 10 -6"/>}
  </svg>;
}
