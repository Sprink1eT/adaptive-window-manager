# v0.4 美术方向重新提案 · 交付索引

2026-12-13 · 任务 task_7d2df93ba110 · 主持：首席审美总监 Claude Opus 5.5。**提案，未经用户选择。** 任务原文见 [direction.md](direction.md)（保留未改）。

## 先看这三样

1. **定稿高保真样片**：双击 `final\index.html`（离线可用，无网络请求）。开屏约 0.8 s 后进入首页，任意键跳过。左侧导航有四页：
   - 首页
   - 排布舞台：A 热键、Tab 换方案、1–3 直选、Esc 取消、Enter 确认
   - 教学：完整演示
   - 设置：窗口背景五选一、控件光学、系统开关模拟

   标题栏“背景为网页模拟”胶囊始终可见。
2. **决策说明**：[decision.md](decision.md)，包括三个方向的反向批评、淘汰理由、四轮迭代、同意与不同意用户的地方、需要拍板的 4 个问题，以及测了什么、没测什么。
3. **证据接触表**：
   - `evidence\_sheet-directions.png`：A/B/C 第 1 轮与定稿对照
   - `evidence\final\_sheet-stage-full.png`：完整演示连续帧
   - `evidence\final\_sheet-stage-daily.png`：日用连续帧，深色
   - `evidence\final\_sheet-app.png`：16 种界面状态

## 入口

| 文件 | 内容 |
| --- | --- |
| `final\index.html` | 定稿：开屏、首页、排布舞台、教学、设置 |
| `final\stage.html` | 定稿舞台独立回放（完整演示 / 日用快速 / 减少动态 × 浅 / 深 / 高对比） |
| `directions\A-drafting\index.html` | 方向 A 制图台（第 1 轮） |
| `directions\B-lighttable\index.html` | 方向 B 灯箱（第 1 轮，已淘汰） |
| `directions\C-correspondence\index.html` | 方向 C 对应线（第 1 轮） |

地址参数（截图复现用）：
- 通用：`#theme=light|dark|system`、`#material=mica|micaAlt|acrylic|solidLight|solidDark`
- 系统开关模拟：`#transp=off`、`#hc=1`、`#rm=1`、`#inactive=1`、`#optics=flat|lite|full`
- 页面与舞台：`#page=home|stage|learn|settings`、`#mode=full|daily|reduced`、`#t=秒`（舞台冻结在该时刻）、`#splash=0`
- 取证用：`#pose=1`（控件停在运动中的一帧）、`#selftest=1`（交互自检）

## 目录

| 目录 | 内容 |
| --- | --- |
| `briefs\` | 二级任务书（公共条款、optics、motion）与回执 `receipts.md` |
| `research\` | 本人亲看记录 `director-notes.md`、汇总 `summary.md`、参考网页渲染 `refs\`（仅本机研究证据，不进样片） |
| `optics\` | 二级 v04-optics 交付：research / control-matrix / verdict / 草图 |
| `motion\` | 二级 v04-line-motion 交付：research / principles / alternatives / 草图 |
| `lib\` | 共用：`tokens.js`（颜色、字号、时长、曲线、弹簧的唯一来源）、故事数据、原创图标、弹簧、画师、舞台运行器 |
| `final\` | 定稿样片源码 |
| `evidence\round1~3\`、`evidence\final\` | 每轮真实渲染（无头 Edge 只渲染本页） |
| `tools\` | 渲染、接触表、令牌检查、交互自检脚本 |

## 二级子树（已回报，未递归）

| 名称 | 代理 / 模型 | 工作树 | Dispatch | 结果 |
| --- | --- | --- | --- | --- |
| v04-optics | claude / claude-sonnet-5-5 / high | `D:\02_工作与项目\窗口管理器-data\orca-worktrees\v04-optics`（分支 `Sprink1eT/v04-optics`，无改动） | ctx_2a7c5f093aa8 | succeeded，44 条来源 |
| v04-line-motion | codex / gpt-6.2-sol / high | `D:\02_工作与项目\窗口管理器-data\orca-worktrees\v04-line-motion`（分支 `Sprink1eT/v04-line-motion`，无改动） | ctx_53962ce3541c | succeeded，38 条来源 |

两个工作树都是 Orca 记录用的空工作区，仓库零改动。启动时为 keep-open，去留由主管决定。

## 复跑检查

```powershell
$d = "$env:LOCALAPPDATA\AdaptiveWM\debug\v04-art-direction"
& "$d\tools\selftest.ps1"                                                  # 日用 25/25
& "$d\tools\selftest.ps1" -Hash 'splash=0&selftest=1&mode=reduced&rm=1'    # 减动
python -I "$d\tools\check_tokens.py" $d                                    # 令牌与离线
```

渲染脚本只起绑定 127.0.0.1 的临时静态服务，用无头 Edge 截页面本身，每次使用干净的浏览器配置。

## 边界遵守

- 只写本目录。
- 仓库只读：无提交、无分支改动、无 PR。
- 没有安装任何东西，只用本机已有的 Edge、Python、Pillow、Node 语法检查。
- 没有抓取桌面，没有操作真实窗口，没有修改系统。
- 只读访问公开网页，没有发送用户数据。
- 参考网页截图只放在 `research\refs\`，不进入任何样片。
- 样片里的图标、应用名、文档内容全部原创自建。
