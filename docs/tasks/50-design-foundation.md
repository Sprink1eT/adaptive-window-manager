# 任务 50：设计基础与无障碍夹具

- **分支**：`feat/50-design-foundation`　**依赖**：无（令牌部分需等用户确认风格 A/B）
- **允许修改**：`src/wm/ui/tokens.py`、`theme.py`、`icons.py`、`app_icon.py`、`widgets/`、`scripts/`、`tests/test_ui_design.py`、`tests/test_a11y.py`、`docs/current/design-system.md`

## 目标
把 [design-language.md](../current/design-language.md) 的决定落成代码基础，供 51–60 复用。

## 规格
1. **令牌增量**（方案 A 见文档第 4 节）：`SHAPE`、`SPRING_SPATIAL/EFFECTS/BOUNCY`、`accent_container` 色对、display 字阶；`motion.py` 增加按 `SPRING_*` 取弹簧的入口和**速度档**倍率（快/适中/华丽，设置项 `motion_style_speed`，默认适中；任务 60 使用）。
2. **应用图标**：主 SVG + 导出脚本（`scripts/export_icons.py`）→ ICO 多尺寸；托盘简化版；亮/暗任务栏都清晰。给出 3 个候选概念图让用户选（放 PR 描述，不进仓库）。
3. **图标集**：按需从 Material Symbols Rounded 补图标到 `icons.py`，在 `docs/current/design-system.md` 列出出处与协议。
4. **无障碍夹具**：`scripts/ui_a11y_dump.py`（用 `uiautomation` 打印本程序 UIA 树，含 Name/ControlType/AutomationId/状态）；`tests/test_a11y.py`（Windows 上断言关键控件；Linux 上跳过并说明）；给 `widgets` 里的 Button/IconButton/ToggleSwitch/SegmentedControl/KeyCaps/Badge 补齐 `QAccessibleInterface` 或确认 Qt 默认够用；形成“新增自绘控件的无障碍清单”写入 design-system.md。
5. **降低透明度支持**：`theme` 增加 `transparency_enabled()`（读 Windows 个性化“透明效果”设置），浮动层材质据此降级。

## 验收
- 令牌、图标、夹具都有单元测试；`ui_gallery.py` 亮/暗各一张新令牌展示图。
- 用夹具能在真机打印出设置页的 UIA 树，且所有按钮 Name 非空（缺失的当场补）。
- design-system.md 同步更新。

## 手动测试清单
- [ ] 任务栏深/浅色下托盘图标清晰；资源管理器里 exe 图标正确
- [ ] Windows“透明效果”开/关，浮层都可读
- [ ] 用 Narrator 或 Inspect.exe 能读出设置页主要控件名称
