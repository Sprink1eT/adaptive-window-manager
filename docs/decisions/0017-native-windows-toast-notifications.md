# 0017 自动适配提示改用 Windows 官方通知渠道，废止自定义透明提示窗

- 状态为提议，合入主线后生效
- 2026-12-21，用户决定
- 修订 [0010](0010-design-language.md) 和 [0011](0011-design-language-amend.md) 中自动适配提示窗与双卡叠放的条款

## 为什么改

用户需要知道新窗口是否调整成功，并能迅速撤销。独立 WebView2 提示窗为此引入了跨进程高度同步、双卡叠放、悬停计时和焦点校验，数轮实测仍卡在通知布局。M3a 优先验证适配和撤销，停止扩展自绘提示与配套像素探针。

## 用户能看到什么

- 只有窗口实际改变且撤销已就绪，才可发成功通知。正文使用通用结果。只有身份、权限和回读均已核实的普通窗口才可附上尺寸。私密、受保护或身份不明的窗口不显示尺寸。所有目标均不展示目标应用名、图标、窗口标题、路径、网址或内容。点击正文打开主窗口相关状态页。
- 同时只保留最新一条可撤销通知。后端将操作标识绑定到本次 `sessionId`、`toastId`、`undoToken` 和修订号，收到点击后重新验证。点击时复核身份、权限和隐私状态。目标转为受保护、身份失效或权限不足时，使该轮操作失效，撤回通知中心及应用内的旧副本。过期、重复、跨会话或已被取代的操作不得撤销其他窗口。
- “撤销”直接调用已有的绑定撤销流程，不激活主窗。失败时只提供“打开适窗”，重试和放弃留在主窗。成功、取代或到期后清理对应 Tag 和 Group，旧轮清理不能误删新轮。
- 尊重系统通知权限、静音和勿扰，不播放自定义声音。关闭横幅不放弃撤销权。系统可能完全不显示通知，应用仍应提供可用的撤销入口，不以横幅、通知中心历史或全局热键必然可用为前提。

## 接入条件

1. [#283](https://github.com/Sprink1eT/adaptive-window-manager/issues/283) 验证 Windows App SDK 的 `Microsoft.Windows.AppNotifications.AppNotificationManager`。按微软的[桌面通知建议](https://learn.microsoft.com/en-us/windows/apps/develop/notifications/)与[自包含部署说明](https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/self-contained-deploy/deploy-self-contained-apps)，由构建流程生成 Rust 绑定，随 NSIS 分发所需运行文件，用户无需另装运行库。先安装点击处理器，再注册和发送。必须验证干净安装、同组替换、激活、清除历史及退出注销。编译、打包或 `IsSupported()` 成功均不足以放行。
2. 验证通过后由 [#277](https://github.com/Sprink1eT/adaptive-window-manager/issues/277) 接线并实测焦点、撤销、连续适配和失败入口。验证不通过或系统渠道不可用时允许 M3a 暂无通知，禁止改走旧 API 或自绘弹窗。通知故障不能阻断适配与撤销。
3. 官方通知合入并完成实测后才做 [#278](https://github.com/Sprink1eT/adaptive-window-manager/issues/278)。先单独提交旧专用 IPC 与共享样例的契约清理，再删除自绘宿主与专用探针。归档旧分支不代表主线已删代码。

[设计系统](../current/design-system.md) 的 V3.5、V4、V5.2、V6.1 和 V6.2 不再约束自动适配通知的层级、材质、倒计时或动画。这些外观与交互由 Windows 管理。
