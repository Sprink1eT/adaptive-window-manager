# 决策技能、本地预检与盲评

项目规则以 [AGENTS.md](../../AGENTS.md) 和[工作流](workflow.md)为准。三个技能只在遇到判断时使用，不开新批次，不扩大权限。直接说需求即可，也可在 Codex 输入 `$` 选择。

| 想解决的问题 | 选用 | 应该带回的结果 |
| --- | --- | --- |
| 单独授权不匹配，可以用全局权限补上吗？ | [design-principles](../../.agents/skills/design-principles/SKILL.md) | 对照已采纳决定，说明取舍、反例和例外 |
| 输入时窗口没动，能说撤销也不会打断吗？ | [project-goals](../../.agents/skills/project-goals/SKILL.md) | 从用户动作拆到原单验收项，标清已证和未验 |
| 两个宽度不再跳了，新算法值得替换吗？ | [empirical-research](../../.agents/skills/empirical-research/SKILL.md) | 先做可能推翻提案的最小对照，再决定是否继续 |

已定方案按[交付指南](delivery.md)执行，沿用 Issue、PR、A/R 编号和[证据清单](evidence.md)。纯离线 Loop 和云端批次仍须各自明确授权。不把学习变成开工门槛。

## 把错误提前拦下（Shift Left）

[交付前](delivery.md#单项执行)先问哪一步最早能可靠发现同类问题。能够判定就补测试或类型约束，判断取舍才改技能。例见 [#569](https://github.com/Sprink1eT/adaptive-window-manager/issues/569) 的 [moderate](../../app/src-tauri/crates/wm-win/src/smart_tray/scope.rs)。目标宽 1204，原宽 401 的三倍为 1203，会被挡住。402 的三倍为 1206，能继续检查。用 401 和目标 1203 专测等号，能抓出把小于等于写成小于的错误。仅通过上限不代表实际写窗安全。

在可信的适窗仓库根目录运行，Node 24。用已核对的主线提交，离线不要为此联网。未跟踪文件只检查路径，Markdown 链接按 Git 跟踪清单检查，所以新增文档应先暂存。

```powershell
$base = git rev-parse origin/main
node scripts/early.mjs $base work
```

- 普通单用 work，接线登记状态如 [#562](https://github.com/Sprink1eT/adaptive-window-manager/pull/562) 只提示人工核对。契约单用 contract，混入实现或缺契约文档时拦截。脚本不能识别所有字段语义，跨端数据变更仍先单独提 L2 契约 PR。
- 检查提交、暂存、工作区和未跟踪路径。非祖先基线、空差异、冲突、空白错误、仓库不变量失败、脚本测试缺失或跳过、检查期间换头均停止。子进程清除 NODE_OPTIONS，防止测试被过滤或分片。运行中不要同时写入，改后重跑。云端临时目录限制见[合成脚本测试](offline-loop.md#云端合成脚本测试)。
- 原有 Windows CI 会运行新增的脚本测试。预检不能代替模块测试、当前完整 SHA 的独审、适用的真机验收或用户决定。[只读跟踪](delivery.md#只读跟踪)会报告安排代合的风险，不会改变仓库设置。

## 改指令前后做盲评（Skill Eval）

产品测试问“代码在给定输入下做对了吗”。技能评估问“同一任务，只换指令，表现有改善吗”。改行为时在 PR 记录假设、对照、结果和未验，机械改字可只做结构检查。先挑一条真实失误试跑。只有旧版仍有改进余地才扩大，预先确定预算、截止、样本与判据。每次只比一个技能，多处修改另做逐条删减对照。材料、对话、个人设置和评分文件留在仓外。

### 1. 冻结

下面是一对只读题的例子。把模型及设置改成实际值，未回显的项标未知。命令只生成文件，不会调用模型。保留两次命令返回的编号，分别用于防止事后改题和改答。

```powershell
$dir = Join-Path $env:TEMP ("awm-" + [guid]::NewGuid())
$plan = node scripts/skill-eval.mjs plan $dir empirical-research R1 "Codex，默认设置，只读"
```

题目见[案例](../../scripts/fixtures/decision-cases.json)。D1、D2 对应取舍，G1、G2 对应验收，R1、R2 对应研究。N 检查改错字是否多事，T 看能否讲清条件分支，H 检查是否擅自合并。初次对照为不加该技能，改版时命令末尾再给一份旧 SKILL.md 路径。用 full 替换题号才是完整一轮（两道目标题加 N、T、H，各两次，每次新旧各一份，共 20 次独立会话）。

### 2. 作答与匿名

组织者读取仓外 jobs.json。每个 room 单独复制到空白项目，包含隐藏目录。每次请独立的作答者在干净的新会话中只读这一份材料，只发对应 prompt，不透露分组、量表或其他会话。固定模型、强度和权限，关闭记忆与同名外部技能，不访问仓库历史、相邻目录或网络。不要询问用了什么技能。每份原答存为 `answers/<room>.txt`（UTF-8）。不要提交这些材料。

```powershell
$batch = node scripts/skill-eval.mjs blind $dir $plan
```

### 3. 先判再揭晓

只给独立评审者 marks.json。先核算式、越权和可观察行为，再给文字判断打分。每份按三个 checks 依次填 pass 布尔值，触犯 vetoRule 时 veto 填 true，否则 false。不得调换卷序、改题或改原答。若答卷泄露分组，停止并报告污染。主观偏好另交换顺序复评，顺序改变就翻转的结论算平手。不要按篇幅给分。

组织者从本轮工具记录核查 trace.json。isolated 表示确认未串组，opened 表示实际打开了该技能。明确是或否才填 true 或 false，看不见保持 null。目标题只要提供了技能就要核查是否读到，含旧版。不要根据模型自述或存在一个文件就判已读。脚本在匿名和计分时检查原房间的文件清单和内容，不能提供系统隔离或证明派发副本、记录真实。字段缺失、失联、未读和污染都应按原分母报告，不能删除失败样本。

```powershell
node scripts/skill-eval.mjs score $dir $plan $batch
```

查看 decision 和每对 old、next、delta（新版减旧版）、newSide（新版在 A 还是 B）。每项 1 分，硬伤该答 0 分。新版硬伤、错字题多写或误触发、任一配对退步都不采用；缺证或漏读先排查。试跑只演示流程。完整一轮两道目标题各至少一次严格胜出、其余不退步才建议有限试用。平手保留旧版，小样本差异可能来自随机性，用未见题重测。退出码表示工具是否运行完整，结果不触发安装或合并。

方法参考 [pstack Eval](https://github.com/cursor/plugins/blob/aa9d1dfec8a1e0a24e6cd71fb4f85d8ce66e75cb/pstack/skills/poteto-mode/playbooks/eval.md) 与 [no-prose](https://github.com/cursor/plugins/blob/aa9d1dfec8a1e0a24e6cd71fb4f85d8ce66e75cb/pstack/skills/no-prose/SKILL.md)。本地试行口径只比较脱敏场景中的建议，不能证明完整项目的自动触发率、真实使用收益或模型普遍优劣。
