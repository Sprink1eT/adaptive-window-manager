# 适窗 · Agent 工作入口

目标是让用户打开软件后少手调，保住原有内容、焦点和操作。主工程在 [app/](app/README.md)，旧 Python 仅修严重问题。先读[产品路线](docs/current/product.md)、[#237 当前进度](https://github.com/Sprink1eT/adaptive-window-manager/issues/237)和领取的 Issue。主线已合入的决定有效，历史方案、现场授权、演示与旧草稿均不能直接继承。

## 先选任务，再动代码

- 参考[协作地图](CONTRIBUTING.md)确定唯一写入者、分支、可改范围、时间盒与完成检查。按[工作流](docs/process/workflow.md)处理暂停、风险和独审。范围或产品取舍不明先问。修错先复现并补回归。
- 0023 先验信息可得性、成本与可信边界，见[长期任务书 #696](https://github.com/Sprink1eT/adaptive-window-manager/issues/696)。区分眼前、已改变、未见尺寸。无新增信息或成本证据时停止尺寸调优。按[决策技能](docs/process/decision-skills.md)选择 project-goals、design-principles、empirical-research。
- 跨端数据先单独合入 L2 契约再接线。权限、隐私、真实写窗、焦点和热键按 L2 验收。写窗、撤销、DPI/DWM、真机或隐私相关任务先读[安全底线](docs/process/safety-guardrails.md)。离线不碰真实窗口或 UIA，截图和个人资料留在仓外。
- 真机、安装、发布、离线循环及云端批次分别需要明确授权。按[交付指南](docs/process/delivery.md)验证。换人时在原单留提交、实测、缺口、下一步，标明是否持有写入权。
- 用户暂缓或缺少非作者独审时停止交付。用户按已审提交逐单决定是否合并。换头重验并重问，不自动合并或排队。
