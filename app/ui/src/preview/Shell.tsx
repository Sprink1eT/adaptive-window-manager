import { useEffect, type Dispatch, useState, type CSSProperties } from "react";
import { setForceReducedMotion, setThemeMode } from "../theme";
import { Icon } from "./Icon";
import { Signal } from "./Signal";
import { Landscape } from "./Landscape";
import { GlassFilter } from "./Glass";
import { Stage } from "./Stage";
import { Tile } from "./Sample";
import { GroupDesk, initialGroup } from "./GroupDesk";
import { sizeText } from "./Setup";
import { apps, matches, samples, type Action, type Scene, type Feedback } from "./model";

const pages = { group: "窗口编组", preview: "窗口体验", apps: "应用管理", settings: "设置" };
type Page = keyof typeof pages;
const themeNames = { "跟随系统": "system", "浅色": "light", "深色": "dark" } as const;
const corners = ["同心圆角", "连续圆角"] as const;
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
  const [page, go] = useState<Page>("group");
  const [group, setGroup] = useState(initialGroup);
  const [intro, setIntro] = useState(true);
  const [style, setStyle] = useState<Feedback>("这样就好");
  const [theme, setTheme] = useState<keyof typeof themeNames>("跟随系统");
  const [reduce, setReduce] = useState(false);
  const [corner, setCorner] = useState<typeof corners[number]>("连续圆角");
  const [glass, setGlass] = useState(true);
  const [hidden, setHidden] = useState(false);
  const [expanded, expand] = useState(false);
  const [replay, setReplay] = useState(0);
  const count = apps.filter(id => scene.windows[id].approval?.enabled).length;

  useEffect(() => {
    setThemeMode(themeNames[theme]);
    setForceReducedMotion(reduce);
  }, [theme, reduce]);

  const status = scene.paused ? "自动调整已暂停" : count ? "已开启自动调整" : "仅手动试调";
  const hide = () => {
    setIntro(false);
    setHidden(true);
    setReplay(0);
  };
  const switchPage = (next: Page) => {
    if (next === page) return;
    setIntro(false);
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

  const smooth = corner === "连续圆角";
  return <div className={"shell" + (expanded ? " expanded" : "") + (glass ? "" : " solid") + (smooth ? " continuous" : "")}>
    {glass && <GlassFilter/>}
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
      {page !== "group" && <div className="headline">
        <h1>{pages[page]}</h1>
        {page === "preview" && <div className="sampleControls">
          <select aria-label="模拟应用" value={scene.active}
            onChange={e => { setReplay(0); send({ type: "switch", id: e.target.value as Scene["active"] }); }}>
            {apps.map(id => <option key={id} value={id}>{samples[id].title}</option>)}
          </select>
          <button className="reopen" onClick={() => { setReplay(0); send({ type: "reopen" }); }}>
            <Icon name="reload" size={16}/>模拟重新打开
          </button>
        </div>}
      </div>}
      {page === "group" ? <GroupDesk group={group} change={setGroup} intro={intro} mode={style} setMode={setStyle}/> : page === "preview" ? <>
        <div className="demo">
          <Stage scene={scene} dispatch={action => { setReplay(0); send(action); }}
            style={style} replay={replay} review={() => switchPage("apps")}/>
        </div>
        <div className="detail">
          <strong>标题栏反馈</strong>
          {feedback}
          <button className="replay" onClick={() => setReplay(n => n + 1)}><Icon name="replay"/>重播示例</button>
          <p>贴顶时移到下沿，窄窗反馈单独显示</p>
        </div>
      </> : page === "apps" ? <>
        <h2>允许新窗口自动调整</h2>
        <p>已开启 {count} 个应用。建议宽高、工作区和缩放都与认可记录相符时，才自动调整。文件示例还要匹配侧栏和布局来源。</p>
        <div className="panel">{apps.map(id => {
          const { approval, proposal, layout } = scene.windows[id];
          const name = samples[id].title;
          const changed = approval && proposal && !matches(approval, scene.area, proposal.frame, layout);
          return <div className="row appRule" key={id}>
            <Tile id={id}/>
            <div>
              <strong>{name}</strong>
              <small>{!proposal ? "暂无可用建议" : !approval?.enabled ? "仅手动试调" : scene.paused ? "已允许，当前暂停" : changed ? "待重新认可" : "已允许自动调整"}</small>
              {approval && <p>已认可 {sizeText(approval.size)} · 工作区 {sizeText(approval.area)} · {approval.area.scale}%</p>}
              {approval?.layout && <p>认可条件 · {approval.layout.wide ? "加宽" : "常规"}侧栏 · {approval.layout.supplied ? "应用提供布局" : "仅看外框"}</p>}
              {!proposal ? <p>暂时无法判断，保留原样</p> : (!approval || changed) &&
                <p>当前建议 {sizeText(proposal.frame)} · 工作区 {sizeText(scene.area)} · {scene.area.scale}%</p>}
              {changed && layout && <p>本次条件 · {layout.wide ? "加宽" : "常规"}侧栏 · {layout.supplied ? "应用提供布局" : "仅看外框"}</p>}
              {changed && <button className="renew" aria-label={(approval.enabled ? "重新认可" : "认可并开启") + name} onClick={() => send({ type: "approve", id })}>
                {approval.enabled ? "重新认可" : "认可并开启"}
              </button>}
            </div>
            <button className="secondary" aria-label={"查看" + name + "窗口"} onClick={() => { send({ type: "switch", id }); switchPage("preview"); }}>查看窗口</button>
            {approval ? <Toggle name={name + "自动调整"} on={approval.enabled} change={() => send({ type: "toggle", id })}/> :
              <button className="secondary" aria-label={"认可并开启" + name} disabled={!proposal} onClick={() => send({ type: "approve", id })}>认可并开启</button>}
          </div>;
        })}</div>
        <p className="scopeHint">认可只影响以后打开的模拟窗口，不会改动当前窗口。每个应用只保留一组认可记录。</p>
      </> : <>
        <div className="cornerStudy" role="group" aria-label="提示细节放大对照">
          <Landscape scene="desk" banner/>
          <span className="studyLabel">提示细节</span>
          <div className="magnified" aria-hidden="true">
            <Signal mode={style} label="这样就好"/>
          </div>
          <Options name="提示圆角" choices={corners} value={corner} change={setCorner}/>
          <span className="roundFallback">此浏览器使用同心圆角</span>
        </div>
        <h2>外观</h2>
        <div className="panel">
          <div className="row">
            <strong>颜色模式</strong>
            <Options name="颜色模式" choices={Object.keys(themeNames) as (keyof typeof themeNames)[]} value={theme} change={setTheme}/>
          </div>
          <div className="row">
            <div><strong>液态玻璃</strong><p>仅用于控件。便签和提示保留实色。</p></div>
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
      <footer>{page === "group" ? "点色块或滚轮切换，拖标题栏试贴边 · 反馈是预设示例，不读取真实窗口" :
        "仅文件示例可提供自身布局 · 不读取或操作真实窗口 · 刷新后重置"}</footer>
    </main>
  </div>;
}
