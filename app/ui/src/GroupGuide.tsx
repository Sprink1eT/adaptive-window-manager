import { useState } from "react";
import "./group-guide.css";

const examples = [
  { id: "photo", name: "相册" },
  { id: "note", name: "笔记" },
  { id: "file", name: "文件" },
] as const;
type Example = typeof examples[number]["id"];

function ExampleIcon({ id }: { id: Example }) {
  return <svg viewBox="0 0 20 20" width="18" height="18" aria-hidden="true" fill="currentColor">
    {id === "photo" ? <>
      <rect x="1" y="1" width="18" height="18" rx="5"/>
      <circle cx="13.5" cy="6.5" r="2.2" className="group-paper"/>
      <path d="M3 14l4.5-6 3.5 4.5 2-2 4 5H5z" className="group-paper"/>
    </> : id === "note" ? <>
      <rect x="3" y="1" width="14" height="18" rx="3"/>
      <path d="M7 6h6M7 10h6M7 14h3" fill="none" className="group-rule" strokeWidth="1.6" strokeLinecap="round"/>
    </> : <>
      <path d="M1 5q0-2 2-2h5l2 2h7q2 0 2 2v8q0 2-2 2H3q-2 0-2-2Z"/>
      <path d="M2 7h16v2H2z" className="group-paper"/>
    </>}
  </svg>;
}

function Sample({ id }: { id: Example }) {
  if (id === "photo") return <>
    {[0, 1, 2].map(i => <svg key={i} viewBox="0 0 48 30" preserveAspectRatio="xMidYMid slice">
      <circle cx={i === 1 ? 12 : 34} cy="10" r="3.5" className="group-paper"/>
      <path d={i === 1 ? "M-4 30L26 6l28 24" : "M-4 30L13 9l26 21"} fill="currentColor" opacity=".6"/>
      <path d={i === 1 ? "M0 16Q12 16 30 30H0" : "M9 30Q30 14 48 15V30"} fill="currentColor"/>
    </svg>)}
  </>;
  if (id === "note") return <div className="group-lines"><b/><b/><b/></div>;
  return <><ExampleIcon id="file"/><ExampleIcon id="file"/><ExampleIcon id="file"/></>;
}

// 仅在本页演示，不依赖编组开关或系统窗口。
export function GroupGuide() {
  const [current, select] = useState(0);
  const { id, name } = examples[current];
  return <section className="group-guide" aria-label="编组示意">
    <div>
      <h2>用便签切换窗口</h2>
      <p>点按示意便签，切换叠放的窗口。数字是当前窗口的序号。</p>
    </div>
    <div className="group-stage">
      <div className="group-strip" role="group" aria-label="示意窗口" data-current={id}>
        {examples.map((item, index) => <button key={item.id} type="button"
          aria-label={`示意 · ${item.name}，第 ${index + 1} 个，共 ${examples.length} 个`}
          aria-pressed={index === current} data-app={item.id}
          onClick={() => select(index)}>
          <ExampleIcon id={item.id}/>
          <span className="group-count" aria-hidden="true">
            <span>{examples.map(({ id }, i) => <span key={id}>{i + 1}</span>)}</span>/{examples.length}
          </span>
        </button>)}
      </div>
      <div className="group-window" aria-hidden="true" data-app={id}>
        <div className="group-title">{name}
          <svg viewBox="0 0 42 8" width="42" height="8" fill="none" stroke="currentColor">
            <path d="M1 4h6m11-3h6v6h-6zm17 0 6 6m0-6-6 6"/>
          </svg>
        </div>
        <div className="group-body"><Sample id={id}/></div>
      </div>
    </div>
  </section>;
}
