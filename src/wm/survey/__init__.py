"""排布偏好调查工具：收集真人窗口排布偏好，并与求解器候选对比。

运行 ``python -m wm.survey`` 打开调查界面，``python -m wm.survey.analyze`` 生成报告。
纯逻辑（吸附、归一化、IoU、存储、统计）不依赖 Qt，界面部分延迟导入。
"""

from __future__ import annotations
