# Adaptive Window Manager（内容感知自适应窗口管理器）

一个 Windows 托盘小工具：按 `Ctrl+Alt+F`，当前窗口变成“内容刚好装下、面积尽量小”的尺寸，并按应用记住，下次一键恢复。

> 状态：规划完成，开发尚未开始。计划见 [docs/plan.md](docs/plan.md)，任务见 [docs/tasks/](docs/tasks/)。

## 开发

需要 Windows 10/11、Python 3.12 和 [uv](https://docs.astral.sh/uv/)。

```powershell
uv sync
uv run pytest
uv run awm        # 阶段 1 完成后可用
```

## 给 AI Agent

开始任何任务前先读 [AGENTS.md](AGENTS.md)。

## 路线

1. 手动记忆与一键恢复
2. 自动探测最优尺寸（能力 A）
3. 日常化与 UI 打磨
4. 多窗口排布预研（能力 B，本地视觉模型）
