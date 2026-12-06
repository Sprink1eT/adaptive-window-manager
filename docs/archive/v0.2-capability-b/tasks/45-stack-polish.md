# 任务 45：叠放打磨——切换过渡动画 + 悬停缩略预览 + 错位规整

> 交接对象：Codex（GPT）。起草日期 2026-12-06。依赖：PR #36（叠放切换坞）已合并。
> 先读 `AGENTS.md`、`docs/design-system.md`，再读本文件。**拆成两个 PR**（见“交付拆分”）。

## 背景

居中叠放模式（任务 42）把一组窗口逐级错开叠在屏幕中央；PR #36 加了切换坞
（`src/wm/ui/stack_dock.py`）：叠放区下沿的胶囊条，每个窗口一个 chip，滚轮 / 点击 / `Ctrl+Alt+\``
切换。交互原型在 https://claude.ai/artifact/7NB5FrdmEDqkWP65VEYnMg ，请把它当作动效和视觉的参照
（时长、缓动、浮起 / 下沉的幅度都能在右侧参数面板里看到）。

现状的三个不足，就是本任务要解决的：

1. 切换时目标窗口是瞬间置前，没有过渡；
2. 坞上悬停 chip 看不到该窗口里是什么；
3. 叠放窗口错位不够规整（尺寸各异的窗口左上 / 右下边缘参差，露出的标题条不等宽）。

## 范围

### A. 切换过渡动画（PR 1）

目标：按切换键 / 滚轮 / 点击后，用户看到“目标窗口从叠放里升起并滑到最前”，总时长 ≤ 280 ms，
系统关闭动画时（`motion.animations_enabled()` 为 False）直接瞬切。

做法（已定，不要换成逐帧 `SetWindowPos` 移真实窗口，那会卡顿并让应用反复重排）：

- 新增 `src/wm/ui/stack_transition.py`：一个**全透明、置顶、鼠标穿透、不抢焦点**的过渡层窗口
  （标志照抄 `overlay.py` 的 `overlay_window_flags()`）。
- 流程：先 `capture.capture_window(目标hwnd)` 取一张目标窗口截图（被遮挡部分也完整）→ 过渡层在目标当前
  位置显示这张图 → 动画：先上浮约 6 px 并放大 1.01，再以减速曲线滑到最前位置（即真实窗口最终的矩形）
  → 动画结束的同一帧调用 `winapi.activate_window`，再立刻隐藏过渡层。
- 原最前窗口的“下沉变暗”这一版**不做**（真实窗口没法缩放），只做目标窗口的动画。
- 动效只用 `wm.ui.motion` 和 `tokens.MOTION / EASING`，不要写时长字面量。需要新曲线先在 tokens 加，并在 PR 里说明。
- 不隐私：微信等隐私应用（`settings.local_only_apps`）**不截图**，对它们直接瞬切。
- 截图失败（`CaptureError` / 窗口最小化）一律回退为瞬切，不报错弹窗。

### B. 悬停缩略预览（PR 1）

坞上悬停某个 chip 约 250 ms 后，在 chip 上方弹出一张预览卡：窗口缩略图 + 应用名。

- 卡片用设计系统组件和令牌（参考 `wm/ui/widgets/flyout.py` 的 `paint_shadow`、`Palette.flyout`），不抢焦点、鼠标穿透。
- 缩略图来源同样是 `capture.capture_window`，**缓存**：同一 hwnd 在 2 秒内复用，坞隐藏时清空缓存；
  同样跳过隐私应用（显示应用名 + 图标占位，不显示截图）。
- 截图在工作线程做，主线程只接收结果（AGENTS.md 规则 5）。
- 鼠标移开或坞隐藏时立即隐藏预览；快速扫过多个 chip 只为最后停下的那个截图。

### C. 叠放错位规整（PR 2，独立）

目标：叠放组里每个后景窗口露出**等宽**的标题条，边缘对齐成整齐的阶梯。

- 改 `src/wm/arrange/search.py` 的 `_stack_cascade_rect` 及 `_centered_stacked_candidate`（约 2181 / 2240 行）。
- 规则：以主窗口左上角为基准，第 k 个后景窗口的左上角 = 主窗口左上角向左上偏移 `k × step`（`stack_offset_px`，24–48 px，已有）；
  **右 / 下边缘**允许因窗口尺寸不同而不齐，但左上阶梯必须严格等距。
- 约束保持：只依赖 `(lead_rect, step_index)`，增删末尾窗口时其余窗口零位移（现有测试保护，别破坏）；
  左上放不下时改向右下的逻辑保留。
- 这是纯逻辑，必须补单元测试（`tests/test_stacked_mode.py` 里加用例）：等距、零位移、贴边回退。

## 要改 / 新增的文件

| 文件 | 内容 |
| --- | --- |
| `src/wm/ui/stack_transition.py`（新） | 过渡层窗口 + `play_transition(hwnd, from_rect, to_rect, on_done)` |
| `src/wm/ui/stack_preview.py`（新） | 悬停预览卡 + 缩略图缓存 |
| `src/wm/ui/stack_dock.py` | chip 悬停计时、调用预览；`StackDock` 新增 `hover_changed` 信号即可，别大改绘制 |
| `src/wm/app.py` | `_activate_stack_target` 里在置前前调用过渡；`_show_stack_dock` 保持不变 |
| `src/wm/arrange/search.py` | PR 2：错位规整 |
| `tests/test_stack_transition.py`、`tests/test_stack_preview.py`、`tests/test_stacked_mode.py` | 单元测试（offscreen） |
| `docs/design-system.md` | 补一小节“叠放切换动效”记录时长 / 曲线取值 |

**不要改**：`wm.types` 公共接口、`StackCycler` 的公共签名（`peek_group` / `resolve_hwnd` / `resolve_next` 已稳定）。

## 复用清单

- 动效：`wm.ui.motion.make_animation / duration / easing / animations_enabled`；`tokens.MOTION`（faster 83 / fast 167 / normal 250 / slow 400）、`tokens.EASING`（decelerate / standard）。
- 几何：`wm.ui.geometry.physical_to_logical_rect / qt_screens / find_screen`（输入都是物理像素，Qt 用逻辑坐标，DPI 缩放必须换算）。
- 坞定位：`stack_dock.place_dock`。
- 主题：`ThemeAware`、`theme_manager.current_theme()`；不写颜色字面量（徽章色板是已有例外，别再新增）。
- 浮层窗口标志：`overlay.overlay_window_flags()`。

## 已知坑（务必读）

1. **截图会话（WGC 黄框）**：`capture_window` 会开 Windows 图形捕获会话，目标窗口会出现黄色边框，并且会话缓存在模块里。
   用完一批截图后要调用 `capture.close_all()`；坞隐藏时必须调用，否则黄框一直挂着。不要给用户的窗口留黄框。
2. **过渡层只能“盖”，不能“代替”**：动画期间真实窗口还没置前；动画最后一帧再 `activate_window`，并且在**同一事件循环拍**里隐藏过渡层，
   否则会闪一下旧画面。过渡层窗口必须鼠标穿透 + `WindowDoesNotAcceptFocus` + `WA_ShowWithoutActivating`，不能抢走前台。
3. **最佳尺寸恢复会改窗口大小**：`_activate_stack_target` 会先把目标窗口恢复缓存最佳尺寸再置前，因此过渡的“终点矩形”要用 `target.rect`，不是截图时的窗口矩形。
4. **DPI**：截图是物理像素，Qt 控件是逻辑像素；多显示器混合缩放时先换算再画。真机是 2560×1440 单屏，但别写死 1.0。
5. **坞在 Qt 里不是 QObject 父子关系**：`AppController` 不是 `QObject`，`QTimer(self)` 会直接崩（#36 里踩过），定时器 / 控件不要传它做 parent。
6. **隐私应用**：`settings.local_only_apps`（默认含 wechat.exe / weixin.exe）一律不截图。
7. **云端 Linux 测试**：`QT_QPA_PLATFORM=offscreen`，先装 `libegl1 libgl1 libxkbcommon0 libfontconfig1 libdbus-1-3`；`test_winapi / test_app / test_tray / test_stacked_mode` 在 Linux 无法导入（`WINFUNCTYPE`），这类测试在 Windows 上跑。
   `test_instance::test_notify_triggers_activated` 在 main 也失败，与本任务无关。
8. 文件长度：`runner.py` / `arrange_preview.py` 已经偏长，别往里塞新东西；新逻辑放新文件。

## 交付拆分

- **PR 1**：A + B（`feat/45-stack-transition`），其中过渡和预览可以分两个提交。
- **PR 2**：C（`feat/46-stack-regular`）。
- 每个 PR：目标分支 `main`，开 PR 前先 rebase 最新 `main`；提交信息 `模块: 描述`；PR 描述写“做了什么 / 怎么测的 / 已知问题”。

## 验收标准

A 过渡动画
- [ ] 滚轮、点击 chip、`Ctrl+Alt+\``、`Ctrl+Alt+Shift+\`` 四种切换都有过渡，肉眼 ≤ 280 ms，无最后一帧闪烁。
- [ ] 系统“动画效果”关闭时瞬切；隐私应用瞬切；截图失败回退瞬切。
- [ ] 过渡期间前台窗口不被过渡层抢走；动画结束后目标窗口是前台，位置尺寸 = `target.rect`。

B 预览
- [ ] 悬停 250 ms 出现，移开立即消失；同一窗口 2 秒内不重复截图；坞隐藏后 `close_all()` 已调用，目标窗口没有残留黄框。
- [ ] 隐私应用不显示截图。

C 规整
- [ ] 5 个尺寸各异的窗口叠放后，左上阶梯严格等距；增删末尾窗口其余窗口零位移；左上放不下时仍回退右下。

通用
- [ ] `uv run ruff format --check . && uv run ruff check . && uv run pytest`（Linux 上用 offscreen，Windows 专属测试在 Windows 上跑）通过，mypy 对新文件干净。
- [ ] **在用户 Windows 上真机实测**（单屏 2560×1440，用 3–4 个互相重叠的真实窗口，如记事本 / 资源管理器 / Edge），把每项勾选结果和截图说明写进 PR 描述；
      实测不要改动用户已有窗口的大小（测完还原）。
- [ ] 文档同步：`docs/design-system.md` 补动效小节。

## 完成后

在 PR 描述里列出：新增的 tokens（如有）、过渡实际耗时（日志里记录 `elapsed_ms`）、仍未解决的问题。合并由用户操作。
