# v0.3 开发任务与进度

来源：用户 2026-12-07 对 [ux-ideas.md](../proposals/ux-ideas.md) 的逐条意见。每个任务 = 一个分支 = 一个 PR（见 [AGENTS.md](../../AGENTS.md)）。设计语言见 [design-language.md](../current/design-language.md)。

| 编号 | 任务 | 对应用户意见 | 依赖风格选择？ | 前置 |
| --- | --- | --- | --- | --- |
| 50 | 设计基础与无障碍夹具（令牌增量、应用图标、UIA 夹具） | 总体 | 部分 | — |
| 51 | 边缘隐藏条 + 弹性飞出菜单 | 1 | 是 | 50 |
| 52 | 快捷键方案、占用检测与冲突处理 | 2 | 否 | — |
| 53 | 托盘菜单黑框修复与右键菜单整理 | 3 | 修复否，美化是 | — |
| 54 | 首次使用引导与循环动画 Demo | 4 | 是 | 50 |
| 55 | 排布预览重做（拖动调整、图标、弹性动画、修遮罩 Bug） | 5 | 是 | 50 |
| 56 | 配置库只留“恢复默认”（去导入导出） | 6 | 否 | — |
| 57 | 隐私：阅后即焚与数据最小化 | 7 | 否 | — |
| 58 | 统一通知（边缘条气泡 + 水滴分离效果） | 8 | 是 | 50、51 |
| 59 | 自动保存 + 危险区 | 9 | 否（视觉小） | — |
| 60 | 排布动画风格（制图拟物 / 网格吸附）与速度档 | 10 | 是 | 50、55 |
| 61 | 启动开场动画（尺寸阶梯 + 色散） | 2026-12-07 追加 | 是 | 50 |

> **分工（2026-12-07）**：前端/高审美 → Trae 的 MiniMax M4，后端 → 哈基米；每个混合任务拆成 `a`（后端）与 `b`（前端）两个 PR，详见 [handoff/assignment.md](../handoff/assignment.md)。下面的任务文件描述整体需求，各自只做自己那一半。

## 主分支进度

2026-12-08 核对 GitHub `main`（`6429e15`）。合并状态以 PR 为准，Windows 验收单独记录。

| 任务 | 已合并 | 下一步 |
| --- | --- | --- |
| [50 设计基础](50-design-foundation.md) | 50b 令牌、图标和组件无障碍 [#66](https://github.com/Sprink1eT/adaptive-window-manager/pull/66)，设计定稿 [#67](https://github.com/Sprink1eT/adaptive-window-manager/pull/67)、[#70](https://github.com/Sprink1eT/adaptive-window-manager/pull/70) | 50a 补 UIA 夹具、系统透明效果读取、动效速度档；实测托盘图标与 Narrator/Inspect |
| [51 边缘条](51-edge-capsule.md) | 51a 停靠几何和状态机 [#64](https://github.com/Sprink1eT/adaptive-window-manager/pull/64) | 51b 接入可见边缘条、浮出菜单和动效，验证全屏避让与不抢焦点 |
| [52 快捷键](52-hotkeys.md) | 52a 探测、迁移、暂挂与重绑 [#63](https://github.com/Sprink1eT/adaptive-window-manager/pull/63) | 52b 完成录制控件、冲突推荐、互换和重置 |
| [53 托盘](53-tray-menu.md) | 53a 圆角黑框修复与左键开窗 [#62](https://github.com/Sprink1eT/adaptive-window-manager/pull/62) | 53b 菜单分组、图标及键帽对齐 |
| [54 首次引导](54-onboarding.md) | — | 54a 引导状态和重新查看入口；54b 引导窗口与四组循环演示 |
| [55 排布预览](55-arrange-preview.md) | v0.2 预览可用；主模块已有辅助模块 | 55a 用真机先复现蒙版层级，再按需拆分主模块、补拖拽缩放/吸附与学习回写；55b 卡片、图标和动效 |
| [56 恢复默认](56-restore-defaults.md) | 移除配置库导入导出、恢复默认后端 [#68](https://github.com/Sprink1eT/adaptive-window-manager/pull/68) | 设置页入口和确认交给 59b |
| [57 隐私](57-privacy.md) | 隐私捕获守卫 [#59](https://github.com/Sprink1eT/adaptive-window-manager/pull/59)，审计、过期清理与只读统计 [#69](https://github.com/Sprink1eT/adaptive-window-manager/pull/69) | 隐私说明、保留期和只读清单入口交给 59b；补录真机验收 |
| [58 通知](58-notifications.md) | — | 58a 统一 API、队列、定位与时间轴；51b 就绪后由 58b 接入边缘气泡和卡片栈 |
| [59 自动保存与危险区](59-autosave-danger-zone.md) | `ui/danger.py` 已有危险操作后端 | 59a 补防抖、失败回滚和强确认状态机；59b 接设置页、三项危险操作及隐私区 |
| [60 排布动效](60-motion-styles.md) | 已有通用弹簧和幻影层 | 55 就绪后做 60a 时间轴和降档、60b 网格/制图渲染器 |
| [61 启动动画](61-launch-animation.md) | 50b 图标前置已满足 | 61a 启动时机与开关；61b 尺寸阶梯、色散和降级路径 |

## 推荐执行顺序

1. **建立真机基线。** 从最新 `main` 构建测试包，按任务书核实托盘浅/深色与 DPI、左键开窗、实际注册的快捷键、恢复默认和隐私清理。用隔离窗口和测试数据检查真实叠放热键、B 站黑边提示→适配→撤销→冷却。涉及覆盖安装或清除数据时使用隔离环境。
2. **先做 50a、52b、53b、54a。** 50a 给后续 UI 提供无障碍验收基础。52b、53b 可在各自已合并的后端之上开工。54a 对接 54b 的引导状态和入口。
3. **接通主要体验。** 51b 完成边缘条；55a 先处理蒙版问题，再进入 55b；59a 和 59b 打通自动保存、危险区和隐私设置。54b 在引导入口和设计基础就绪后接入。
4. **完成通知与动画。** 58a 可先做队列与时间轴，58b 等边缘条就绪；60 在 55 就绪后推进。61 可基于已定稿图标独立推进，优先验证冷启动事件循环和开机自启跳过。

每项改动独立提 PR，按 [AGENTS.md](../../AGENTS.md) 跑自动检查。需要真机的部分在 Windows 实测并在 PR 勾选，界面改动按任务书附验收证据。

## 所有任务共用的验收（不再逐个重复）

- 零颜色/字号/毫秒字面量，只用 `wm.ui.tokens` 与 `wm.ui.widgets`；新界面纳入 `scripts/ui_gallery.py` 的亮/暗截图。
- 满足 design-language.md 第 7 节无障碍规则（Name、角色、键盘可达、`scripts/ui_a11y_dump.py` 输出贴 PR）。
- 动画：尊重系统“动画效果”开关和 `motion.rich_motion()`；真实窗口只 `SetWindowPos` 一次；弹性只用于自己的浮层。
- 浮层不抢焦点；撤销栈、隐私应用（微信等）规则不变。
- 单文件 ≤ 400 行（超 600 必须拆）、函数 ≤ 40 行；PR 描述含“做了什么 / 怎么测 / 已知问题”。
- 文案是面向最终用户的中文，不写开发说明。
