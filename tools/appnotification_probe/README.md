# #283 · Windows App SDK 通知验证

这是一份 x64 Rust 探针，随专用 Tauri NSIS 包的 `probe283/` 目录分发。普通构建和 CI 不下载这两份 NuGet 包、不打包探针，Tauri 主进程也没有接入 #277。验证失败就暂时没有官方通知，不启用旧提示窗。

## 构建与复核

构建机使用项目已有的 Windows MSVC、Cargo、Node 和 PowerShell 7。在仓库根目录运行下列命令。脚本优先读取用户 NuGet 缓存中的官方包，否则下载至探针自己的 `target/` 并核对 SHA-256。试验包使用独立名称和标识，目标是在干净系统上无需用户另装 Windows App Runtime。

```powershell
./tools/appnotification_probe/build.ps1
cargo test --manifest-path tools/appnotification_probe/Cargo.toml --locked
Push-Location app
npm ci
npm run tauri -- build --bundles nsis --config ../tools/appnotification_probe/tauri.probe.json --ci --no-sign -- --locked
Pop-Location
```

先用 7-Zip 在空目录解出 `AdaptiveWM-Probe283_*-setup.exe` 中的 `probe283/`，与 `tools/appnotification_probe/target/nsis/` 逐文件比对哈希。只启动解出的 `appnotification-probe.exe`。不要在已有适窗安装的电脑上运行安装器。完整安装测试应使用干净的独立 Windows 环境。

| 参数 | 观察结果 |
| --- | --- |
| 无 | 只查 `IsSupported`。即使成功也无法证明能注册。 |
| `--register` | 以普通非提权用户启动，先绑 `NotificationInvoked`，再注册、读设置和本探针历史条数，最后 `UnregisterAll`。不发送通知。 |
| `--show` | 仅在按[真机流程](../../docs/process/workflow.md#真机验收)获准后执行。先确认通知启用且本探针历史为空。前两条抑制横幅，验证单 Tag 删除和分组旧条。第三条静默覆盖，回读须只剩本轮新条。点击“测试撤销”验证原进程收到本轮按钮参数，不接真实撤销服务。 |

确认 `removed_by_tag=true`、`verified_step=0/1/2`、`activated=undo`、`history_cleanup=Ok(())`、`unregister_all=Ok(())` 和退出码 0。正文或旧参数不能算成功。通知过期和等待点击的期限均为 40 秒。超时或错误同样尝试清理并以非零退出。不要通过关闭系统静音或更改通知设置绕过失败。

## 已查证的依赖

- [微软自包含部署说明](https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/self-contained-deploy/deploy-self-contained-apps#dependencies-on-additional-msix-packages)明确本地通知不依赖 Singleton。未打包进程的 COM 注册由 [Register](https://learn.microsoft.com/en-us/windows/apps/develop/notifications/app-notifications/app-notifications-console#register-for-app-notifications) 完成。
- [Foundation 2.7.2](https://www.nuget.org/packages/Microsoft.WindowsAppSDK.Foundation/2.7.2) 提供 WinMD 和 `Microsoft.WindowsAppRuntime.dll`。清单只嵌入其 `runtimes-framework/package.appxfragment` 第 49–50 行声明的两种激活类。由 `windows-bindgen` 生成投影，独立于主程序的 `windows 0.58`。
- Foundation 依赖 [InteractiveExperiences 2.7.2](https://www.nuget.org/packages/Microsoft.WindowsAppSDK.InteractiveExperiences/2.7.2)。`dumpbin /dependents Microsoft.WindowsAppRuntime.dll` 显示延迟加载 `Microsoft.Internal.FrameworkUdk.dll`。两份 DLL 均取自各包的 `runtimes-framework/win-x64/native/`，两包 `license.txt` 相同，随探针保留一份。许可第 1、3 节涉及测试和分发条件，本次只做内部验证。
- SDK [实现](https://github.com/microsoft/WindowsAppSDK/blob/v2.7.2/dev/AppNotifications/AppNotificationManager.cpp#L253-L326)在 `UnregisterAll` 内已撤销 COM 注册。随后重复调用 `Unregister` 会报未注册。

## 2026-12-21 本机证据与边界

Windows 10.0.26300 x64。同一份已嵌入清单的诊断程序在低完整性沙箱下 `IsSupported=true`，`Default()` 返回 `0x80070005`。普通用户中完整性下 `Default()` 与回调绑定成功。[SDK 获取未打包身份](https://github.com/microsoft/WindowsAppSDK/blob/v2.7.2/dev/AppNotifications/AppNotificationUtility.cpp#L43-L95)时可能以写权限打开 HKCU。仅带 Foundation 时 `Register` 以 `0xC06D007E` 退出，同一目录只补充 FrameworkUdk 之后成功注册并注销。

专用 Tauri NSIS 包（4,287,887 字节）解出探针目录下四个文件，哈希与打包输入逐一相符。同机保留旧暂存文件后重建常规 NSIS（3,419,997 字节），文件清单中没有这两份 DLL、探针或旧资源目录。解包后的 `--register` 验证成功，`setting=0`、`initial_history=0`、`unregister_all=Ok(())`，退出码 0。该应用 GUID 对应的注册键已移除，SDK 生成的路径到 NotificationGUID 映射仍存在。

尚未在干净系统实际安装、验证 Tauri 主进程生命周期或调用真实撤销与失败处理。#283 仍未通过，#277 继续后置。
