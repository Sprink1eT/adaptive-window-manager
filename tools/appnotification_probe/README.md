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

先用 7-Zip 在空目录解出 `AdaptiveWM-Probe283_*-setup.exe` 中的 `probe283/`，核对该子目录仅有探针、两份 DLL 和 `license.txt`，与 `tools/appnotification_probe/target/nsis/` 逐文件比对哈希。用 `dumpbin /dependents` 检查每个 EXE 和 DLL 的普通及延迟导入，均不应依赖 `VCRUNTIME140.dll`。只启动解出的 `appnotification-probe.exe`。不要在已有适窗安装的电脑上运行安装器。完整安装测试应使用干净的独立 Windows 环境。

同一路径禁止并发注册。`--register` 和 `--show` 在获取 SDK 身份前独占新建同目录的 `appnotification-probe.instance`，直至注销后释放。遇到已有文件或目录不可写会直接退出。Windows 在关闭句柄时自动删除本轮新建的文件。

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

## 2026-12-21 验证结果

专用 NSIS 的实际安装和卸载在托管机上通过。普通用户的发送、历史覆盖、按钮回调和注销在另一台电脑的隔离解包目录中通过。两次验证的权限和安装状态不同。

### 早期诊断

Windows 10.0.26300 x64。同一份已嵌入清单的诊断程序在低完整性沙箱下 `IsSupported=true`，`Default()` 返回 `0x80070005`。普通用户中完整性下 `Default()` 与回调绑定成功。[SDK 获取未打包身份](https://github.com/microsoft/WindowsAppSDK/blob/v2.7.2/dev/AppNotifications/AppNotificationUtility.cpp#L43-L95)时可能以写权限打开 HKCU。仅带 Foundation 时 `Register` 以 `0xC06D007E` 退出，同一目录只补充 FrameworkUdk 之后成功注册并注销。

旧版 `b877067` 的解包探针（SHA-256 `2465AAEEE8084E4F35127A3848F2648129B5D54EA51F166BD910C9FA50F2F951`）依赖 `VCRUNTIME140.dll`。该轮已回读按 Tag 删除与同组覆盖，未取到点击和最终清理证据。同机保留旧暂存文件后重建常规 NSIS，清单中没有这两份 DLL、探针或旧资源目录。

### 普通用户桌面 · Windows 10.0.26300 x64

提交 `2ffe93d`，[用户亲点回执](https://github.com/Sprink1eT/adaptive-window-manager/issues/283#issuecomment-7905782069)。专用 NSIS SHA-256 为 `6FCAB892ACD6B145598942A87AB6A7321933E6C8E8D3A099B1A389FFBB80081C`，解包探针 EXE SHA-256 为 `21A61A34684B224FF66E6FC1A5E649345FF4F9FF8B510C2223BC19E05565BEB7`。

- 复用 Tauri 的 `static_vcruntime 3.0.0`。暂存目录另放测试文件后，探针目录仍只有指定四文件，哈希与输入一致。两个 EXE 和两份 DLL 的普通及延迟导入均无动态 VC++ 运行库。探针清单含两个激活类和 `asInvoker`。
- 个人系统只解包，未安装。单独 `--register` 通过。另一次 `--show` 验证了按 Tag 删除、同 Tag/Group 覆盖，回读仅剩最新一条。用户亲点“测试撤销”，原进程收到 `activated=undo`，随后回读历史为空，注销成功且退出码为 0。进程、实例文件和测量锁均已释放。
- 该机已装 2.7.2 x64 共享运行库。[另一次无横幅注册复核](https://github.com/Sprink1eT/adaptive-window-manager/issues/283#issuecomment-7906601391)直接检查进程加载模块，确认 `Microsoft.WindowsAppRuntime.dll` 和 `Microsoft.Internal.FrameworkUdk.dll` 均来自专用 NSIS 解包目录，且两份 DLL 的 SHA-256 分别与托管机安装文件一致。
- 注册时查到本探针的应用和 COM 活动键。退出后对应的 `AppUserModelId` 活动键和 `CLSID/LocalServer32` 均消失，SDK 仍保留路径到 `NotificationGUID` 的缓存。该轮历史为空，注销、进程退出和锁清理均通过。

### GitHub 托管机 · Windows Server 2025 x64

提交 `1e2d1fc`，[手动调度的安装验收](https://github.com/Sprink1eT/adaptive-window-manager/actions/runs/50761404453/job/156641461403)，镜像 `20261213.340.1`。专用 NSIS SHA-256 为 `4D89C165E9C42D486D5AA50994DBAA0D662933ED251771AD835EE590AE1E57EB`。

- 该机此前无测试包。仅托管验收包跳过 WebView2 安装。按 `currentUser` 静默安装后，探针、双 DLL 和许可文件的 SHA-256 逐一匹配构建输入，卸载清理通过。临时工作流步骤和脚本已移除。
- 管理员高完整性（12288）下，已安装探针的无参入口实际加载了 SDK，按预期返回 `IsSupported=false`。该机没有注册、发送或点击。安装前后可见的共享运行库包均为 2 个，版本未知。

### 未验项

尚未在同一台没有共享 Windows App Runtime 的普通用户环境完成安装、通知点击、注销和卸载。探针回调只校验本轮按钮参数，未接入 Tauri 主进程、产品撤销服务或失败处置页。#283 仍有未验项，#277 尚未接线。
