# v0.3 开发任务与进度（已收尾）

> **2026-12-14 起**：新任务一律开 GitHub Issue，不再新建本目录下的文件（[ADR 0002](../../../decisions/0002-github-issues-and-milestones.md)）。本目录保留作历史。

来源：用户 2026-12-07 对 [ux-ideas.md](../../../proposals/ux-ideas.md) 的逐条意见。每个任务 = 一个分支 = 一个 PR（见 [AGENTS.md](../../../../AGENTS.md)）。设计语言见 [design-language.md](../design-language.md)。

> **2026-12-11 收尾**：v0.3 已收尾。60b、61b 等前端事项推迟到 v0.4，完整清单见 [v0.4-todo.md](v0.4-todo.md)；本文的任务说明、分工与执行顺序保留为 v0.3 历史记录。

> **2026-12-10 范围调整**：用户决定 v0.3 **简化前端、补齐后端**，装饰性动效推迟到 v0.4；v0.4 按“液态玻璃”方向重做前端（调研与路线见 [research/liquid-glass.md](../../../research/liquid-glass.md)）。任务 55、58、60、61 已按此收窄。

| 编号 | 任务 | 对应用户意见 | 依赖风格选择？ | 前置 |
| --- | --- | --- | --- | --- |
| 50 | 设计基础与无障碍夹具（令牌增量、应用图标、UIA 夹具） | 总体 | 部分 | — |
| 51 | 边缘隐藏条 + 弹性飞出菜单 | 1 | 是 | 50 |
| 52 | 快捷键方案、占用检测与冲突处理 | 2 | 否 | — |
| 53 | 托盘菜单黑框修复与右键菜单整理 | 3 | 修复否，美化是 | — |
| 54 | 首次使用引导与循环动画 Demo | 4 | 是 | 50 |
| 55 | 排布预览重做（拖动调整、图标、修遮罩 Bug；弹性动画推迟到 v0.4） | 5 | 是 | 50 |
| 56 | 配置库只留“恢复默认”（去导入导出） | 6 | 否 | — |
| 57 | 隐私：阅后即焚与数据最小化 | 7 | 否 | — |
| 58 | 统一通知（卡片栈 + 边缘条气泡；水滴动画推迟到 v0.4） | 8 | 是 | 50、51 |
| 59 | 自动保存 + 危险区 | 9 | 否（视觉小） | — |
| 60 | 排布动画风格（制图拟物 / 网格吸附）与速度档（60b 推迟到 v0.4） | 10 | 是 | 50、55 |
| 61 | 启动开场动画（尺寸阶梯 + 色散；61b 推迟到 v0.4） | 2026-12-07 追加 | 是 | 50 |

> **分工（2026-12-07，已过期）**：前端/高审美 → Trae 的 MiniMax M4，后端 → 哈基米；每个混合任务拆成 `a`（后端）与 `b`（前端）两个 PR，详见 [handoff/assignment.md](../../handoff/assignment.md)。现行分工见[角色](../../../process/ai-roles.md)。

## 主分支进度（2026-12-11 收尾核对）

| 任务 | 状态 | PR |
| --- | --- | --- |
| [50 设计基础](50-design-foundation.md) | 已完成 | 50b [#66](https://github.com/Sprink1eT/adaptive-window-manager/pull/66)、50a [#73](https://github.com/Sprink1eT/adaptive-window-manager/pull/73)；设计定稿 [#67](https://github.com/Sprink1eT/adaptive-window-manager/pull/67)、[#70](https://github.com/Sprink1eT/adaptive-window-manager/pull/70) |
| [51 边缘条](51-edge-capsule.md) | 已完成 | 51a [#64](https://github.com/Sprink1eT/adaptive-window-manager/pull/64)、51b [#79](https://github.com/Sprink1eT/adaptive-window-manager/pull/79) |
| [52 快捷键](52-hotkeys.md) | 已完成 | 52a [#63](https://github.com/Sprink1eT/adaptive-window-manager/pull/63)、52b [#75](https://github.com/Sprink1eT/adaptive-window-manager/pull/75)、修复 [#77](https://github.com/Sprink1eT/adaptive-window-manager/pull/77) |
| [53 托盘](53-tray-menu.md) | 已完成 | 53a [#62](https://github.com/Sprink1eT/adaptive-window-manager/pull/62)、53b [#74](https://github.com/Sprink1eT/adaptive-window-manager/pull/74) |
| [54 首次引导](54-onboarding.md) | 已完成 | 54a [#76](https://github.com/Sprink1eT/adaptive-window-manager/pull/76)、54b [#80](https://github.com/Sprink1eT/adaptive-window-manager/pull/80) |
| [55 排布预览](55-arrange-preview.md) | 已完成（v0.3 收窄版） | 55a [#84](https://github.com/Sprink1eT/adaptive-window-manager/pull/84)、55b [#88](https://github.com/Sprink1eT/adaptive-window-manager/pull/88)、撤销安全网 [#86](https://github.com/Sprink1eT/adaptive-window-manager/pull/86)、重解保留编辑 [#92](https://github.com/Sprink1eT/adaptive-window-manager/pull/92)、提权窗口检测 [#93](https://github.com/Sprink1eT/adaptive-window-manager/pull/93)；弹性动效推迟到 v0.4 |
| [56 恢复默认](56-restore-defaults.md) | 已完成 | [#68](https://github.com/Sprink1eT/adaptive-window-manager/pull/68) |
| [57 隐私](57-privacy.md) | 已完成 | 隐私捕获守卫 [#59](https://github.com/Sprink1eT/adaptive-window-manager/pull/59)、阅后即焚与保留期 [#69](https://github.com/Sprink1eT/adaptive-window-manager/pull/69) |
| [58 通知](58-notifications.md) | 已完成（v0.3 收窄版） | 58a [#83](https://github.com/Sprink1eT/adaptive-window-manager/pull/83)、58b [#89](https://github.com/Sprink1eT/adaptive-window-manager/pull/89)、托盘通知类型 [#95](https://github.com/Sprink1eT/adaptive-window-manager/pull/95)（PR 号保留）；水滴动画推迟到 v0.4 |
| [59 自动保存与危险区](59-autosave-danger-zone.md) | 已完成 | 59a [#78](https://github.com/Sprink1eT/adaptive-window-manager/pull/78)、59b [#81](https://github.com/Sprink1eT/adaptive-window-manager/pull/81) |
| [60 排布动效](60-motion-styles.md) | 部分完成 | 60a [#90](https://github.com/Sprink1eT/adaptive-window-manager/pull/90)；60b 渲染器与设置页降档提示推迟到 v0.4 |
| [61 启动动画](61-launch-animation.md) | 部分完成 | 61a [#87](https://github.com/Sprink1eT/adaptive-window-manager/pull/87)；61b 完整开场动画推迟到 v0.4 |

其他收尾改动：范围调整 [#85](https://github.com/Sprink1eT/adaptive-window-manager/pull/85)、学习层事务一致性 [#91](https://github.com/Sprink1eT/adaptive-window-manager/pull/91)、计时测试稳定 [#94](https://github.com/Sprink1eT/adaptive-window-manager/pull/94)。

## 推迟到 v0.4

完整清单见 [v0.4-todo.md](v0.4-todo.md)：液态玻璃前端、60b 渲染器与设置页降档提示、58 水滴动画、55 弹性动效、61b 启动动画，以及学习层拟合移出 UI 线程、探测与排布回调的通知类型两项技术债。

## 推荐执行顺序（v0.3 期间，已过期）

1. **建立真机基线。** 从最新 `main` 构建测试包，按任务书核实托盘浅/深色与 DPI、左键开窗、实际注册的快捷键、恢复默认和隐私清理。用隔离窗口和测试数据检查真实叠放热键、B 站黑边提示→适配→撤销→冷却。涉及覆盖安装或清除数据时使用隔离环境。
2. **先做 50a、52b、53b、54a。** 50a 给后续 UI 提供无障碍验收基础。52b、53b 可在各自已合并的后端之上开工。54a 对接 54b 的引导状态和入口。
3. **接通主要体验。** 51b 完成边缘条；55a 先处理蒙版问题，再进入 55b（卡片/图标与淡入淡出）；59a 和 59b 打通自动保存、危险区和隐私设置。54b 在引导入口和设计基础就绪后接入。
4. **完成通知与动画。** 58a 可先做队列、定位与时间轴，58b 等边缘条就绪后接管托盘气泡与卡片栈；60a 在 55 就绪后推进，60b 推迟到 v0.4；61a 可基于已定稿图标独立推进，优先验证冷启动事件循环和开机自启跳过，61b 推迟到 v0.4。

每项改动独立提 PR，按 [AGENTS.md](../../../../AGENTS.md) 跑自动检查。需要真机的部分在 Windows 实测并在 PR 勾选，界面改动按任务书附验收证据。

## 所有任务共用的验收（不再逐个重复）

- 零颜色/字号/毫秒字面量，只用 `wm.ui.tokens` 与 `wm.ui.widgets`；新界面纳入 `scripts/ui_gallery.py` 的亮/暗截图。
- 满足 design-language.md 第 7 节无障碍规则（Name、角色、键盘可达、`scripts/ui_a11y_dump.py` 输出贴 PR）。
- 动画：尊重系统“动画效果”开关和 `motion.rich_motion()`；真实窗口只 `SetWindowPos` 一次；弹性只用于自己的浮层。
- 浮层不抢焦点；撤销栈、隐私应用（微信等）规则不变。
- 单文件 ≤ 400 行（超 600 必须拆）、函数 ≤ 40 行；PR 描述含“做了什么 / 怎么测 / 已知问题”。
- 文案是面向最终用户的中文，不写开发说明。
