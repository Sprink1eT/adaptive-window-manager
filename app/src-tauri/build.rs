/// Tauri 默认清单只有 Common-Controls v6，缺 DPI 声明时进程即使在代码里
/// 尝试 `SetProcessDpiAwarenessContext` 也可能被系统以垫片方式拒掉；
/// 这里保留原依赖并补齐 `dpiAware`/`dpiAwareness`，让嵌入清单与代码核验一致。
const WINDOWS_MANIFEST: &str = r#"<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <dependency>
    <dependentAssembly>
      <assemblyIdentity
        type="win32"
        name="Microsoft.Windows.Common-Controls"
        version="6.0.0.0"
        processorArchitecture="*"
        publicKeyToken="6595b64144ccf1df"
        language="*"
      />
    </dependentAssembly>
  </dependency>
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true/pm</dpiAware>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
    </windowsSettings>
  </application>
</assembly>
"#;

fn main() {
    let attributes = tauri_build::Attributes::new()
        .windows_attributes(tauri_build::WindowsAttributes::new().app_manifest(WINDOWS_MANIFEST));
    tauri_build::try_build(attributes).expect("Tauri 构建脚本失败");
}
