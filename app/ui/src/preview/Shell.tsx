import { useEffect, type Dispatch, useState, type CSSProperties } from "react";
import { setForceReducedMotion, setThemeMode } from "../theme";
import { Icon } from "./Icon";
import { Stage, Tile } from "./Stage";
import { apps, samples, type Action, type Scene, type Feedback } from "./model";

const pages = { preview: "窗口体验", apps: "应用管理", settings: "设置" };
type Page = keyof typeof pages;
const themeNames = { "跟随系统": "system", "浅色": "light", "深色": "dark" } as const;
const styles: Feedback[] = ["一笔轻勾", "这样就好"];

function Mark() {
  return <span aria-hidden="true" className="mark"><i/><i/><i/></span>;
}

function Options<T extends string>({ name, choices, value, change }: {
  name: string;
  choices: readonly T[];
  value: T;
  change: (option: T) => void;
}) {
  return <div role="group" aria-label={name} className="options"
    style={{ "--count": choices.length, "--slot": choices.indexOf(value) } as CSSProperties}>
    <div className="lens" aria-hidden="true"/>
    {choices.map(choice =>
      <button key={choice} aria-pressed={choice === value} onClick={() => change(choice)}>{choice}</button>)}
  </div>;
}

function Toggle({ name, on, change }: { name: string; on: boolean; change: () => void }) {
  return <button className="toggle" role="switch" aria-checked={on} aria-label={name} onClick={change}>
    <span className="lens"/>
  </button>;
}

export function Shell({ scene, send }: { scene: Scene; send: Dispatch<Action> }) {
  const [page, go] = useState<Page>("preview");
  const [top, setTop] = useState(false);
  const [style, setStyle] = useState<Feedback>("这样就好");
  const [theme, setTheme] = useState<keyof typeof themeNames>("跟随系统");
  const [reduce, setReduce] = useState(false);
  const [glass, setGlass] = useState(true);
  const [hidden, setHidden] = useState(false);
  const [expanded, expand] = useState(false);
  const [replay, setReplay] = useState(0);
  const count = apps.filter(id => scene.approved[id]).length;

  useEffect(() => {
    setThemeMode(themeNames[theme]);
    setForceReducedMotion(reduce);
  }, [theme, reduce]);

  const status = scene.paused ? "自动调整已暂停" : count ? "已开启自动调整" : "仅手动试调";
  const hide = () => {
    setHidden(true);
    setReplay(0);
  };
  const switchPage = (next: Page) => {
    if (next === page) return;
    setReplay(0);
    go(next);
  };
  const feedback = <Options name="标题栏反馈" choices={styles} value={style}
    change={value => { setStyle(value); setReplay(n => n + 1); }}/>;

  if (hidden) return <div className="restore">
    <Mark/><strong>适窗已收至模拟托盘</strong>
    <p>{status} · 不会操作真实桌面</p>
    <button className="primary" onClick={() => setHidden(false)}>重新打开适窗</button>
  </div>;

  return <div className={"shell" + (expanded ? " expanded" : "") + (glass ? "" : " solid")}>
    <header>
      <Mark/><strong>适窗</strong><span>交互预览</span>
      <div className="winbuttons">
        <button aria-label="最小化到模拟托盘" onClick={hide}><Icon name="min"/></button>
        <button aria-label={expanded ? "还原" : "最大化"} onClick={() => expand(!expanded)}><Icon name="max"/></button>
        <button aria-label="关闭到模拟托盘" onClick={hide}><Icon name="close"/></button>
      </div>
    </header>
    <aside>
      <nav aria-label="适窗">{(Object.keys(pages) as Page[]).map(key =>
        <button key={key} aria-current={key === page ? "page" : undefined} onClick={() => switchPage(key)}>
          <Icon name={key}/>{pages[key]}
        </button>)}
      </nav>
      <div className="service">
        <div><i className={scene.paused || !count ? "idle" : ""}/>{status}</div>
        <button title="只影响重新打开的模拟窗口" onClick={() => { send({ type: "pause" }); setReplay(0); }}>
          <Icon name={scene.paused ? "play" : "pause"} size={15}/>{scene.paused ? "恢复自动调整" : "暂停自动调整"}
        </button>
      </div>
    </aside>
    <main>
      <div className="headline">
        <h1>{pages[page]}</h1>
        {page === "preview" && <button className="reopen" onClick={() => { setReplay(0); send({ type: "reopen" }); }}>
          <Icon name="reload" size={16}/>模拟重新打开
        </button>}
      </div>
      {page === "preview" ? <>
        <div className="demo">
          <Stage scene={scene} dispatch={action => { setReplay(0); send(action); }}
            top={top} style={style} replay={replay}/>
        </div>
        <div className="detail">
          <strong>标题栏反馈</strong>
          {feedback}
          <button className="replay" onClick={() => setReplay(n => n + 1)}><Icon name="replay"/>重播示例</button>
          <label><input type="checkbox" checked={top} onChange={() => { setTop(!top); setReplay(n => n + 1); }}/>窗口贴顶</label>
        </div>
      </> : page === "apps" ? <>
        <h2>允许新窗口自动调整</h2>
        <p>已允许 {count} 个应用。下次打开时，只有显示条件和认可的尺寸匹配，才自动改大小。</p>
        <div className="panel">{apps.map(id => <div className="row" key={id}>
          <Tile id={id}/>
          <div><strong>{samples[id].title}</strong><p>{!scene.approved[id] ? "仅手动试调" : scene.paused ? "已允许，当前暂停" : "已允许自动调整"} · {samples[id].after[2]} × {samples[id].after[3]}</p></div>
          <button className="secondary" aria-label={"查看" + samples[id].title + "窗口"} onClick={() => { send({ type: "switch", id }); switchPage("preview"); }}>查看窗口</button>
          <Toggle name={samples[id].title + "自动调整"} on={scene.approved[id]} change={() => send({ type: "approve", id })}/>
        </div>)}</div>
      </> : <>
        <h2>外观</h2>
        <div className="panel">
          <div className="row">
            <strong>颜色模式</strong>
            <Options name="颜色模式" choices={Object.keys(themeNames) as (keyof typeof themeNames)[]} value={theme} change={setTheme}/>
          </div>
          <div className="row">
            <div><strong>液态玻璃</strong><p>仅用于设置与详情控件。关闭可减少渲染开销。</p></div>
            <Toggle name="液态玻璃" on={glass} change={() => setGlass(!glass)}/>
          </div>
          <div className="row">
            <div><strong>减少动态效果</strong><p>保留反馈，略去滑动和缩放。默认跟随系统。</p></div>
            <Toggle name="减少动态效果" on={reduce} change={() => setReduce(!reduce)}/>
          </div>
        </div>
        <h2>窗口反馈</h2>
        <div className="panel">
          <div className="row">
            <div><strong>标题栏反馈</strong><p>日常只显示对勾，也可以配上简短的文字。</p></div>
            {feedback}
          </div>
          <div className="row">
            <strong>查看动效</strong>
            <button className="secondary" onClick={() => { go("preview"); setReplay(n => n + 1); }}>
              <Icon name="replay"/>回到窗口体验并重播
            </button>
          </div>
        </div>
      </>}
      <footer>模拟数据 · 不读取或调整真实窗口，刷新后重置</footer>
    </main>
  </div>;
}
