// 与早期相册方案共用八幅原创矢量插画。静态绘图不依赖网络、文件选择或桌面读取。
import { tripColors } from "../../tokens";

export const photos = [
  { name: "湖畔.jpg", art: <svg viewBox="0 0 150 100" aria-hidden="true">
    <path fill={tripColors.lake[0]} d="M0 0h150v100H0Z"/>
    <circle fill={tripColors.lake[1]} cx="98" cy="36" r="16"/>
    <path fill={tripColors.lake[2]} d="M0 26l23 13 28 4 22 13 77-11v55H0Z"/>
    <path fill={tripColors.lake[3]} d="M0 53Q31 66 76 55T150 35V100H0Z"/>
    <path fill={tripColors.lake[4]} d="M0 60H150V100H0Z"/>
    <path fill={tripColors.lake[5]} d="M89 61h20L96 64l16 2-17 2 20 2-41 4 18-4-9-2 10-2-15-1Z"/>
    <path fill={tripColors.lake[6]} d="M0 54l18 11 17 3 19 11 96 9v12H0Z"/>
    <path fill={tripColors.lake[7]} d="M0 80l47-2 28 10 50-17 25-4v33H0Z"/>
  </svg> },
  { name: "雪峰.jpg", art: <svg viewBox="0 0 150 100" aria-hidden="true">
    <path fill={tripColors.peak[0]} d="M0 0h150v100H0Z"/>
    <path fill={tripColors.peak[1]} d="M0 40l30-4 51-3-36-2 68-7 37 2v12H98l-52 6H0Z"/>
    <path fill={tripColors.peak[2]} d="M0 59l24-20 14 7 22-25 14 12 8-5 28 25 16-7 24 20v34H0Z"/>
    <path fill={tripColors.peak[3]} d="M39 46l21-25 14 12 8-5 15 14-15-6-8 3-9-6 2 17-10-16-6 9-2-5Z"/>
    <path fill={tripColors.peak[4]} d="M0 53l41 8 16 7 33-12 38 8 22-11v47H0Z"/>
    <path fill={tripColors.peak[5]} d="M0 58q44 13 80 25l70-16v33H0Z"/>
    <path fill={tripColors.peak[6]} d="M0 91l8-13-3 1 6-15 7 17-3-2 4 9 8-14 5 12 15 5 34-3 37-9 5-16 5 15 5-27 9 24 4-10 4 10v25H0Z"/>
  </svg> },
  { name: "灯塔.jpg", art: <svg viewBox="0 0 150 100" aria-hidden="true">
    <path fill={tripColors.beacon[0]} d="M0 0h150v100H0Z"/>
    <path d="M2 28h84l-33-3-8-3-8 2Z M92 35h45l-20-4Z" fill={tripColors.beacon[1]}/>
    <path d="M0 44h150v56H0Z" fill={tripColors.beacon[2]}/>
    <path d="M0 52h80L0 55Zm20 11h60l-25 1Zm0 10h29L2 75Z" fill={tripColors.beacon[3]}/>
    <path d="M0 100l67-30 12-13 38-4 33 4v43Z" fill={tripColors.beacon[4]}/>
    <path d="M43 100l42-25-7-18 37-4 35 4v43Z" fill={tripColors.beacon[5]}/>
    <path d="M97 100q0-20 24-23t-6-22q44 20 16 24t-20 21Z" fill={tripColors.beacon[6]}/>
    <path d="M99 54l3-25h8l3 25Z" fill={tripColors.beacon[7]}/>
    <path d="M101 36h10v7h-10Zm-2-8 7-7 7 7v2H99Z" fill={tripColors.beacon[8]}/>
    <path d="M105 49h3v5h-3Z" fill={tripColors.beacon[9]}/>
  </svg> },
  { name: "晨风.jpg", art: <svg viewBox="0 0 150 100" aria-hidden="true">
    <path fill={tripColors.dawn[0]} d="M0 0h150v100H0Z"/>
    <path fill={tripColors.dawn[1]} d="M0 36q30 4 56 2l-18 4H0Zm80 20q42-4 70-14v8Z"/>
    <path fill={tripColors.dawn[2]} d="M0 74 15 52 22 56 30 43 40 56 56 57 64 74 88 68 98 72 114 56 123 60 150 40v60H0Z"/>
    <path fill={tripColors.dawn[3]} d="m0 69 22-4 28 12 33-2 17 7 28-12 22-3v33H0Z"/>
    <path fill={tripColors.dawn[4]} d="M0 100V84l18-6 16 6 32 2 19 6 41-8 24 2v14Z"/>
    <path fill={tripColors.dawn[5]} d="M88 12c-19 0-25 20-10 34l7 8h7l7-8c15-14 8-34-11-34"/>
    <path fill={tripColors.dawn[6]} d="M88 12c-11 3-18 20-1 42h3c16-23 10-39-2-42"/>
    <path fill={tripColors.dawn[7]} d="M88 12q-7 14 0 42 7-28 0-42"/>
    <path fill={tripColors.dawn[8]} d="m85 57 1 5h5l1-5Z"/>
    <path fill={tripColors.dawn[9]} d="M48 27a6 6 0 0 0-12 0q0 4 6 10 6-6 6-10m-7 11h2v2h-2Z"/>
  </svg> },
  { name: "林间.jpg", art: <svg viewBox="0 0 150 100" aria-hidden="true">
    <path fill={tripColors.wood[0]} d="M0 0h150v100H0Z"/>
    <circle fill={tripColors.wood[1]} cx="69" cy="25" r="13"/>
    <path fill={tripColors.wood[2]} d="M0 39 28 34 63 54 86 43 107 47 150 22V100H0Z"/>
    <path fill={tripColors.wood[3]} d="M0 32 44 55 62 65 88 61 150 38V100H0Z"/>
    <path fill={tripColors.wood[4]} d="m0 57 14-36 14 34-5-2 7 13 10-31 9 27 7 8 24 2 15-10 7-31 11 27 7-6 15-46 15 31v63H0Z"/>
    <path fill={tripColors.wood[5]} d="m0 40 6-17L14 1l12 40-6-4 9 23-6-2 15 24 21 9 31-4 17-18 7-22 4 7 11-28 10 34 11-13v53H0Z"/>
    <path fill={tripColors.wood[6]} d="m25 100 37-26 10-6 9 2 25 15 17 15Z"/>
    <path fill={tripColors.wood[7]} d="M58 100q27-15 14-22-6-4 5-10-6 6 6 11 14 5-3 21Z"/>
  </svg> },
  { name: "海湾.jpg", art: <svg viewBox="0 0 150 100" aria-hidden="true">
    <path fill={tripColors.bay[0]} d="M0 0h150v100H0Z"/>
    <path fill={tripColors.bay[1]} d="M9 25q15-3 24-2l13-6 12 3 11 5Zm69 7h72l-12-4-11 1-15-5-12 6Z"/>
    <path fill={tripColors.bay[2]} d="M0 47q6-12 19-9l15 7 33 4q23-10 41-10l29 6 13-6v61H0Z"/>
    <path fill={tripColors.bay[3]} d="M0 51h150v49H0Z"/>
    <path fill={tripColors.bay[4]} d="M0 68q60-8 150-6v38H0Z"/>
    <path fill={tripColors.bay[5]} d="M75 30v30H55Zm2 7 15 22H77Z M46 70h45l-24 3Z M85 77h23l-40 2Z"/>
    <path fill={tripColors.bay[6]} d="M52 62h42l-7 5H59Z"/>
    <path fill={tripColors.bay[7]} d="M0 59q8 9 52 16t98 10v15H0Z"/>
    <path fill={tripColors.bay[5]} d="M0 59q45 15 64 14l23 6 63 6v3l-68-7-42-9Z"/>
    <path fill={tripColors.bay[8]} d="m0 49 12 7 4 10 14 11 13 4 15 19H0Z"/>
  </svg> },
  { name: "沙丘.jpg", art: <svg viewBox="0 0 150 100" aria-hidden="true">
    <path fill={tripColors.desert[0]} d="M0 0h150v100H0Z"/>
    <circle cx="51" cy="38" r="18" fill={tripColors.desert[1]}/>
    <path fill={tripColors.desert[2]} d="M0 49q17-7 43 6 13-4 37-3 25-1 38-13l32 6v55H0Z"/>
    <path fill={tripColors.desert[3]} d="M0 61q45 9 77-6 31-21 73-7v52H0Z"/>
    <path fill={tripColors.desert[4]} d="M0 72q103-12 112-29-20 18-10 25l48 20v12H0Z"/>
    <path fill={tripColors.desert[5]} d="M0 69q18-25 63-1 28 11 87 4v28H0Z"/>
    <path fill={tripColors.desert[6]} d="M0 95q87-24 150-23l-29 9-48 19H0Z"/>
    <path fill={tripColors.desert[7]} d="M87 59q30 6 63-1v5q-11-4-63-4"/>
  </svg> },
  { name: "月夜.jpg", art: <svg viewBox="0 0 150 100" aria-hidden="true">
    <path fill={tripColors.night[0]} d="M0 0h150v100H0Z"/>
    <path fill={tripColors.night[1]} d="M109 12a15 15 0 1 0 16 20 13 13 0 0 1-16-20M21 19h2v2h-2zm51-8h2v2h-2zm-9 33h2v2h-2zm69-24h1v1h-1zM40 30h2v2h-2z"/>
    <path fill={tripColors.night[2]} d="m0 55 32-8 20 12 33-13 22 3 43-8v59H0Z"/>
    <path fill={tripColors.night[3]} d="m0 37 22 7 12 11 23 10 24 2 20-5 49-12v50H0Z"/>
    <path fill={tripColors.night[4]} d="M0 52q23 3 52 21 48 10 98-7v34H0Z"/>
    <path fill={tripColors.night[5]} d="m83 77 15-11 16 11v14H83Z"/>
    <path fill={tripColors.night[6]} d="m78 79 20-16 22 16-7-1-15-10-14 10Z"/>
    <path fill={tripColors.night[7]} d="M95 82h6v10h-6Zm-8-3h5v6h-5Zm17 0h6v6h-6Z"/>
    <path fill={tripColors.night[8]} d="m0 70 11-3 2-17 8 23 8 1 11-34 7 20-3-1 12 25 25 5 33 2 15-38 6 22 15-15v40H0Z"/>
  </svg> },
] as const;
