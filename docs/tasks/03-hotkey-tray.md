# 任务 03：`wm.hotkey` 与 `wm.tray`

- **分支：** `feat/03-hotkey-tray`
- **依赖：** 00　**可并行：** 01、02

## 目标

全局快捷键和系统托盘，作为程序常驻的外壳。

## 要点

- `HotkeyManager` 用 `RegisterHotKey`，通过 `QAbstractNativeEventFilter` 在 Qt 事件循环里接收 `WM_HOTKEY`，不要另开消息循环线程。
- 组合键字符串格式：`"Ctrl+Alt+F"`、`"Ctrl+Alt+Shift+F"`，解析函数要有单元测试。
- 注册失败（被其他软件占用）返回 `False`，由上层提示用户。
- 默认快捷键：一键适配 `Ctrl+Alt+F`、重新探测 `Ctrl+Alt+Shift+F`、记住当前尺寸 `Ctrl+Alt+S`、撤销上一步 `Ctrl+Alt+Z`。
- 托盘：`QSystemTrayIcon`，菜单项：一键适配当前窗口、暂停 / 恢复、打开配置库（先置灰）、设置（先置灰）、退出。暂停时图标变灰。
- 托盘菜单的“一键适配当前窗口”要作用于**打开菜单之前**的前台窗口（打开菜单会抢焦点），需在菜单弹出前记录 hwnd。

## 测试

- [ ] 组合键解析单元测试
- [ ] 手动：三个快捷键在 Edge、微信、Terminal 前台时都能触发回调
- [ ] 手动：暂停后快捷键不触发

## 验收标准

- [ ] 上述全部通过；程序空闲时 CPU ≈ 0%
