# 液态玻璃调研与 v0.4 前端方向

2026-12-10 · 调研结论（用户决定：v0.3 简化前端、补齐后端；v0.4 按“液态玻璃”方向重做前端）

## 1. 调研对象

[liquidglass.onemorethink.dev](https://liquidglass.onemorethink.dev) 是一个 React 19 + Tailwind v4 + WebGL2 的组件库，源码在 [bilalgursen/liquid-glass](https://github.com/bilalgursen/liquid-glass)（MIT）。单人维护，2026-10-30 发布首个预览版，之后更新频繁。

**效果原理**：在 DOM 后放一张 WebGL2 画布，把页面自身内容绘成背景，再用着色器做折射和模糊；着色器公式未公开。

**对 Qt 的可用性**：没有任何 Qt 或桌面端指引，代码不能直接用于 PySide6。

## 2. 可借鉴的部分

| 做法 | 价值 |
| --- | --- |
| 控件高度统一（40 / 48 px） | 玻璃控件大小一致，避免厚薄不均的廉价感 |
| 相邻玻璃控件间距 ≥ 8 px | 两层玻璃贴太近会互相折射出脏边 |
| 平面背景用 tinted 而非 clear | 纯透明玻璃在纯色背景上可读性差 |
| 静止时停止渲染循环 | 没有动画就不烧 GPU |
| 不支持时回退普通外观 | 老系统 / 远程桌面必须能降级 |
| 减弱动效时停止弹簧 | 跟随系统“动画效果”开关 |

## 3. 移植障碍

- **折射其他应用窗口需要持续截取桌面**：与隐私规则（微信等隐私应用不截图、不上云）冲突，也带来性能和耗电问题。
- **Qt 没有现成实现**：需要自研 QOpenGLWidget 着色器，并处理逐显示器 DPI 与 Win10 回退。
- **技术栈不可复用**：组件库是 React / Tailwind 的 Web 实现，不能作为代码依赖引入。

## 4. v0.4 推荐路线

- `src/wm/ui/effects.py` 已有 Mica，继续作为内容层材质。
- 浮层改用 **DWM Acrylic**（`DWMSBT_TRANSIENTWINDOW`），配合 QPainter 绘制高光边、内阴影和弹簧动效，做出“玻璃浮在内容上”的观感。
- **真折射只用于背景可控的应用内窗口**（设置页、引导页），不折射其他应用窗口。
- 工程量中到大，约一个版本的前端工作；先由 Opus 出设计方案，再拆任务。

## 5. 参考

- [liquidglass.onemorethink.dev](https://liquidglass.onemorethink.dev)
- [github.com/bilalgursen/liquid-glass](https://github.com/bilalgursen/liquid-glass)（MIT）
- 现有设计语言与材质记录：[design-language.md](../current/design-language.md)、[design-system.md](../current/design-system.md)