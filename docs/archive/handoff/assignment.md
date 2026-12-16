> 归档，仅供回查。当前派工与验收见[工作流](../../process/workflow.md)。

# 任务分工（已过期：v0.3 前）：MiniMax M4（Trae）× 哈基米（Agy）

> **现行协作方式（2026-12-11 更新）**：v0.3 已收尾，本文描述的 MiniMax / 哈基米前后端分工随之结束。现行协作方式是“主管 + Orca 执行者 + 交叉复核”：主管拆任务并通过 Orca 派发给执行者，执行者在独立 worktree 与分支上完成，PR 经交叉复核后由用户合并。
>
> **以下第 1–5 节是 v0.3 前的旧分工与接口约定，已过期（v0.3 前），保留仅供查阅。**

用户 2026-12-07 决定：**前端 / 高审美需求 → Trae 里的 MiniMax M4**；**后端编程 → 哈基米（Agy）**。克劳德大小姐负责审 PR、真机验收、维护文档。

## 原则

1. **同一个文件只有一个负责人。** 混合任务拆成“A 后端半（Agy）”和“B 前端半（MiniMax）”两个 PR，各自文件列表不相交。
2. **后端先行**：Agy 先合并“接口 PR”（纯逻辑 + 函数签名 + 测试 + 假数据），MiniMax 在其基础上做界面。MiniMax 在 Agy 的 PR 合并前可以按下方“接口约定”用假实现并行起步，但必须等接口 PR 合并后 rebase 再提 PR。
3. 接口约定写在本文第 3 节。要改接口：在 PR 描述写“接口变更请求”并通知对方，不要直接改对方文件。
4. 分支名：Agy `feat/<编号>a-<名字>`，MiniMax `feat/<编号>b-<名字>`。

## 1. 分工总表

| 任务 | Agy（后端，哈基米） | MiniMax M4（前端，Trae） | 顺序 |
| --- | --- | --- | --- |
| 50 设计基础 | **50a** UIA 夹具 `scripts/ui_a11y_dump.py`、`tests/test_a11y.py`、`theme.transparency_enabled()`、速度档倍率 `motion.py` 的函数与设置项 | **50b** 令牌增量（`SHAPE`/`SPRING_*`/容器色/display 字阶）、应用图标 SVG 与导出、图标集、widgets 无障碍补齐、gallery 截图 | 50a ∥ 50b；两者互不依赖，**50b 令牌合并后**其余前端任务才开始 |
| 51 边缘条 | **51a** `edge_capsule_logic.py`：停靠几何、悬停状态机、全屏避让、拖动吸附、设置项与托盘开关、探测当前目标窗口 | **51b** `edge_capsule.py`：隐藏/悬停/光效扫过/弹性飞出/菜单的视觉与动画 | 51a → 51b |
| 52 快捷键 | **52a** `hotkey.py`：暂挂/恢复、`probe_combo`、默认键重排与迁移、75% 预设、`PanelBackend` 协议扩展、测试 | **52b** `hotkey_recorder.py` 控件、`pages/general.py` 快捷键区：录制框、冲突/推荐行、互换、重置全部 | 52a → 52b |
| 53 托盘菜单 | **53a** 修复黑色直角底框（窗口标志/透明/圆角诊断，含截图证据）、左键打开窗口 | **53b** 菜单分组与视觉整理（图标、键帽右对齐） | 53a → 53b（53b 很小，可并入后续前端 PR） |
| 54 引导 | 仅 `settings.py` 的 `onboarding_done`、托盘“重新查看引导”入口（**54a，很小**） | **54b** 引导窗口与 4 个循环 Demo 动画 | 54a ∥ 54b |
| 55 排布预览 | **55a** 先拆分 `arrange_preview.py`（纯重构，行为不变）→ 层级 Bug 诊断与修复 → 拖动/缩放/吸附几何纯函数、学习样本回写 | **55b** 蒙版、卡片（图标/大字/缩略图）、拖动交互视觉、弹性入退场 | 55a → 55b |
| 56 恢复默认 | **全部**（删导入导出、恢复默认后端） | — | 独立 |
| 57 隐私 | **全部**（审计表、阅后即焚、保留期清理；设置页“隐私”小节的**文案由 Agy 起草，布局交 MiniMax 59b 统一放**） | — | 独立 |
| 58 通知 | **58a** `notify.py` API、队列/合并/定位计算、水滴颈宽时间轴纯函数、托盘气泡改走新入口 | **58b** 卡片与水滴/消散的绘制与动画 | 58a → 58b（依赖 51） |
| 59 自动保存/危险区 | **59a** 防抖自动保存、失败回滚、危险区三项后端动作、强确认状态机 | **59b** 设置页去底栏、“已保存”提示、危险区分区与确认对话框视觉（含隐私小节布局） | 59a → 59b（依赖 56、57） |
| 60 动画风格 | **60a** `Timeline` 数据结构、网格/制图的步骤时间轴与吸附计算、设置项、性能降档逻辑 | **60b** 两个渲染器（QPainter 全屏浮层） | 60a → 60b（依赖 55） |

## 2. 推荐的整体批次

1. **第 1 批（马上开始，互不冲突）**：Agy：52a、53a、56、57、50a、54a；MiniMax：50b。
2. **第 2 批**：Agy：51a、55a、59a、58a、60a（逐个）；MiniMax：52b、53b、54b。
3. **第 3 批**：MiniMax：51b → 55b → 59b → 58b → 60b。

## 3. 接口约定（后端实现、前端调用；签名是起点，Agy 可补充但不得删改已列出的）

```python
# 52a  wm.hotkey / wm.status.PanelBackend
class HotkeyProbe(str, Enum): OK="ok"; INVALID="invalid"; INTERNAL="internal"; EXTERNAL="external"; ERROR="error"
def probe_combo(combo: str, *, ignore: str | None = None) -> HotkeyProbe
def suggest_alternatives(combo: str, limit: int = 3) -> list[str]
def suspend_for_recording() -> None;  def resume_after_recording() -> None
def reset_hotkeys(names: Collection[str] | None = None) -> None   # None=全部

# 51a  wm.ui.edge_capsule_logic （纯逻辑，无 Qt 控件）
@dataclass(frozen=True) class DockState: edge: Literal["left","right"]; y_ratio: float
class CapsulePhase(Enum): HIDDEN; HOVER; EXPANDED; SUPPRESSED   # SUPPRESSED=全屏/预览中
def hidden_rect(screen: Rect, dock: DockState) -> Rect;  def expanded_rect(...)->Rect
class CapsuleController(QObject):  # 信号 phase_changed(CapsulePhase)、fit_requested(int hwnd)、arrange_requested、undo_requested、cycle_stack_requested、settings_requested
    def on_mouse(self, pos: Point) -> None; def on_click(self) -> None; def current_target(self) -> TargetInfo | None

# 55a  wm.ui.arrange_preview_geom
def snap_rect(rect: Rect, others: Sequence[Rect], screen: Rect, *, grid: int, threshold: int=12, disabled: bool=False) -> Rect
def resize_rect(rect: Rect, handle: Handle, delta: Point, min_size: Size) -> Rect
def commit_user_edit(layout: Layout, edited: Mapping[int, Rect]) -> None   # 计入学习，增益 1.0

# 58a  wm.ui.notify
class Kind(Enum): SUCCESS; INFO; WARNING; ERROR
def show(kind: Kind, title: str, body: str = "", action: NotifyAction | None = None) -> None
def layout_bubble(dock: DockState | None, screen: Rect, size: Size, index: int) -> Rect   # 边缘条旁/右下角
def droplet_neck_width(t: float, distance: float, *, base: float) -> float   # 单调到 0 = 断开

# 59a  wm.settings / wm.ui.danger
class SaveState(Enum): SAVED; SAVING; FAILED
class AutosaveController(QObject): saved=Signal(); failed=Signal(str); def schedule(self, key:str, value) -> None
class DangerAction(Enum): RESET_SETTINGS; CLEAR_LEARNING; CLEAR_ALL_DATA
def describe(action: DangerAction) -> DangerInfo   # 影响范围文案与数量
def execute(action: DangerAction) -> None          # 失败时回滚并抛 DangerError
class HoldConfirm: ...                              # 按住 2 秒状态机，progress 0..1

# 60a  wm.ui.motion_styles.timeline
@dataclass(frozen=True) class Step: t0: float; t1: float; kind: str; payload: Mapping[str, Any]
def build_timeline(style: Literal["grid","drafting"], moves: Sequence[WindowMove], speed: float) -> list[Step]
def frame_state(steps: Sequence[Step], t: float) -> FrameState   # 渲染器只读此结果绘制
```

## 4. 冲突防线

- 每个任务文件（`docs/tasks/<n>-*.md`）的“允许修改”是总边界，拆分后按下表细分：后端半只改 `*_logic.py`/`*_geom.py`/`hotkey.py`/`settings.py`/`status.py`/测试；前端半只改 `ui/` 下的控件、页面、`widgets/`、`tokens.py`、`icons.py` 与 `scripts/ui_gallery.py`。
- `settings.py` 只由 Agy 改（加字段）；MiniMax 需要新设置项时在 PR 里提“接口变更请求”。
- `tokens.py`/`icons.py`/`widgets/` 只由 MiniMax 改。
- 叠放切换动画归龙娘（Codex），谁都别碰 `stack_*.py`。
- 两个 PR 都想改的文件：先合并先到者，后者 rebase；Claude 在审查时负责排序。

## 5. 模型差异提示

- **MiniMax M4（前端）**：审美任务先出“设计说明 + 截图/静态关键帧”，让用户或 Claude 确认视觉方向，再写动画细节；动画数值全部来自令牌，不凭感觉写毫秒。
- **哈基米（后端）**：先写测试再写实现；纯逻辑放 Linux 能跑的模块；不能在云端验证的 Windows 行为，在 PR 写“需要真机测什么”，由 Claude 在用户电脑上实测。
