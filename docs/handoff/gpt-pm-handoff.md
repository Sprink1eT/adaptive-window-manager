# 项目总管交接：克劳德大小姐 → GPT（Codex）

交接日期：2026-12-08。原因：Claude 本周额度严重不足，用户（Yutian）决定由 GPT 接任项目总管。Claude 之后只在被点名时出现。本文是接任者的唯一入口，读完即可开工。

## 1. 项目是什么

“窗口管理器”：Windows 托盘小工具（Python 3.12 + uv + PySide6），内容感知的自适应窗口管理，用户自用的日常工具。仅 Windows，单块 2K 16:9 显示器，RTX 4080 Laptop（12GB）。

- **能力 A（v0.1，已完成）**：单个活动窗口探测最优尺寸（断点/层级探测 + 宽高比规则，不全屏），缓存后一键恢复。
- **能力 B（v0.2，已完成）**：多窗口自动排布（VLM 理解 + 几何求解），含预览、撤销、居中叠放模式、叠放切换坞、隐式偏好学习、视频黑边适配（Ctrl+Alt+V）。
- **v0.3（进行中）**：界面与体验阶段，设计语言 = Material 3 Expressive 叠在 Fluent 2 上（方案 A，用户已选定）。任务 50–61，见 `docs/tasks/`。
- VLM：本地 Ollama Qwen3.5 9B 优先（备选 gemma4:e4b / qwen3-vl:4b），云端 Qwen（百炼）→ DeepSeek 兜底；微信等隐私应用只走本地。
- 仓库：https://github.com/Sprink1eT/adaptive-window-manager（私有）；用户本地目录 `D:\02_工作与项目\窗口管理器`。

## 2. 当前状态（截至 main = 6429e15，2026-12-08）

**没有 open PR。** 所有已提 PR 都已合并（#6–#70，其中 #14 被 #22 取代）。

v0.3 任务完成情况（按 `docs/handoff/assignment.md` 的 a=后端 / b=前端 拆分）：

| 任务 | 状态 |
| --- | --- |
| 50b 令牌/应用图标/图标集/组件无障碍 | ✅ #66（图标定稿 #67、#70） |
| 50a UIA 夹具 `scripts/ui_a11y_dump.py`、`tests/test_a11y.py`、`theme.transparency_enabled()`、`motion.py` 速度档 | ❌ 未做（仓库里没有） |
| 51a 边缘条纯逻辑 | ✅ #64（`ui/edge_capsule_logic.py`） |
| 51b 边缘条视觉（`edge_capsule.py`） | ❌ |
| 52a 快捷键后端 | ✅ #63 |
| 52b 快捷键录制控件与设置页 | ❌ |
| 53a 托盘黑框修复、左键开窗 | ✅ #62 |
| 53b 托盘菜单分组美化 | ❌（很小，可并入后续前端 PR） |
| 54a/54b 引导 | ❌ |
| 55a/55b 排布预览重做（先拆 `arrange_preview.py`，现 597 行） | ❌ |
| 56 恢复默认（去导入导出） | ✅ #68 |
| 57 隐私（阅后即焚/保留期清理） | ✅ #69 |
| 58a/58b 统一通知 | ❌ |
| 59a/59b 自动保存 + 危险区（`ui/danger.py` 已有雏形，`AutosaveController` 未有） | ❌ |
| 60a/60b 排布动画风格 | ❌ |
| 61 启动开场动画 | ❌ |

建议下一批：**第 1 批剩余**（50a、54a、52b、53b）→ **第 2 批**（51b、55a、59a、58a、60a、54b）→ **第 3 批**前端（55b → 59b → 58b → 60b、61）。依赖关系与接口签名见 `assignment.md` 第 1–3 节，不要改已列出的签名。

其他已完成的基础设施（#53 CI、#54 mypy、#55 卡死看门狗、#56 WGC 空闲定时器、#57 懒加载、#58 UX 提案 `docs/proposals/ux-ideas.md`、#59 隐私守卫、#49 安装包 Inno Setup、#45–#48 瘦身/打包）均已合并。

## 3. 分工

| 角色 | 谁 | 负责 |
| --- | --- | --- |
| 项目总管 | **GPT** | 排期、派任务、审 PR、维护文档/记忆、跟用户沟通 |
| 前端/高审美 | MiniMax M4（在 Trae 里） | `ui/` 控件、页面、`widgets/`、`tokens.py`、`icons.py`、`scripts/ui_gallery.py`；启动提示词 `docs/handoff/trae-minimax-kickoff.md` |
| 后端 | 哈基米 = Agy（Antigravity） | 纯逻辑、热键、`settings.py`（只有它改）、状态机、几何/时间轴、测试；提示词 `docs/handoff/agy-kickoff.md` |
| 审查 / 真机测试 / 偏逻辑的前端 | 龙娘 / 白龙 = Codex | 审 PR（`chatgpt-codex-connector[bot]` 自动审核闭环见 AGENTS.md）、在用户电脑实测、接偏逻辑的前端任务 |
| 用户 | Yutian | **自己点合并**；学生，边做边学，需要中文讲解 |

昵称：Claude=克劳德大小姐/大小姐，Agy=哈基米，Codex=龙娘/白龙。

## 4. 规则（详见 `AGENTS.md`，下面是最容易踩的）

1. **一个任务一个分支一个 PR**，目标 main；分支 `feat/<编号>a-<名字>`（后端）/ `feat/<编号>b-<名字>`（前端）；开 PR 前 rebase 最新 main。
2. **同一文件只有一个负责人**（见 assignment.md 第 4 节）；要改对方文件，在 PR 写“接口变更请求”。
3. **提交信息格式：`模块: 描述`**（中文描述）。
4. 开 PR 前：`uv run ruff format --check . && uv run ruff check . && uv run pytest`（Linux 用 `QT_QPA_PLATFORM=offscreen`），mypy 能过就过；失败要贴输出。
5. **涉及真实窗口/热键/托盘/捕获的 PR，合并前必须在用户的 Windows 电脑上真机测试**（用 Remote Control，目录 `D:\02_工作与项目\窗口管理器`，用独立 worktree，测完恢复主目录分支）。用户已授权这类测试，不要再问许可。通过后才请用户合并。
6. **用户自己合并**，任何人不要代合；不要 force-push 别人的分支。
7. 代码质量：单文件 ≤400 行（>600 必须拆）、函数 ≤40 行；界面零颜色/字号/毫秒字面量，只用 `wm.ui.tokens` 与 `wm.ui.widgets`；无障碍规则见 `docs/current/design-language.md` 第 7 节；每个界面 PR 贴 3 张截图。
8. 不提交截图、.env、密钥、数据库；隐私应用（微信）规则与撤销栈不变。
9. 用户偏好：**果断删除明显无用的代码**。

## 5. 已知遗留 / 待验证

- 真实 `Ctrl+Alt+\`` 热键触发 `cycle_stack` **从未真机测过**。
- B 站黑边提示的完整流程（真实视频黑边 → 提示 → 适配 → 撤销 → 冷却）**未测**。
- 用户电脑装的是**旧版**。需要用 `scripts\build_installer.ps1`（Inno Setup）从最新 main 重新打包安装，之后才能验收新界面（图标、托盘等）。
- 启动闪窗（38 个临时 Qt 窗口）已被 #57 懒加载修掉，但用户装的旧版仍有。
- 栈切换后续（切换动画 / 缩略图 vs 更整齐的偏移）等用户决定；点 chip 会恢复缓存最佳尺寸（会改窗口大小）。
- 已知小问题：`tests/test_instance.py::test_notify_triggers_activated` 在个别环境失败（环境问题，有 #fix/instance-test-process 相关修复，先确认是否仍复现）；exe 瘦身（PySide6-Essentials、onedir）只评估未实施。
- 用户决定：配置不做导入导出，只留恢复默认；隐私 = 阅后即焚；**不再考虑 TRAE 大赛**。

## 6. 用户偏好

- 全程**中文**讲解，注释写中文、标识符写英文；回复先给结论，别写长文。
- **图标/视觉细节必须导出 1024px 放大自查**再交付，用户会放大检查（圆角用超椭圆 Squircle n=4、层间缝同心均匀）。
- 应用图标定稿：靛蓝圆角底板 #6D6BF5→#3F37C9，大中小三窗左下对齐 + 标题栏三圆点；托盘 ≤20px 去圆点（`docs/design/app-icon/README.md`）。
- 偏好**窗口居中叠放 + Alt+Tab** 胜过不重叠平铺；重叠惩罚应可学习。
- 喜欢简洁、一个视觉重心；动画精致（弹性、水滴、制图拟物等见任务 51/58/60）。
- 用户额度紧：任务尽量分给 MiniMax/Agy/Codex，别开大批子代理。
- 用户装了 ego-browser，需要浏览器时可用。

## 7. 接任后的第一周建议

1. 先让 Codex 在用户电脑上用最新 main 重新打包安装，并验收 #62–#70 的真机项（托盘黑框、左键开窗、图标、隐私清理、恢复默认）。
2. 把第 1 批剩余任务（50a、54a 派 Agy；52b、53b 派 MiniMax）分发出去。
3. 补测上面两个“从未测过”的流程。
4. 每次有结论就更新 `docs/tasks/README.md` 的状态，保持本文第 2 节同步。

## 8. 参考文档索引

`AGENTS.md`（规则）· `docs/handoff/assignment.md`（分工/接口）· `docs/tasks/README.md` + `50..61-*.md`（任务）· `docs/current/design-language.md`（设计语言）· `docs/current/plan.md`、`plan-b.md`（方案）· `docs/current/privacy.md`、`packaging.md` · `docs/proposals/ux-ideas.md`（用户 10 条意见来源）· `docs/archive/`（v0.1/v0.2 历史）。
