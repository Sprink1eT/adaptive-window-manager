use std::{env, path::PathBuf};

fn main() {
    // 和 Tauri 主程序一致，干净系统无需另装 VC++ 运行库。
    static_vcruntime::metabuild();
    let root = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let metadata = root.join("target/metadata/Microsoft.Windows.AppNotifications.winmd");
    assert!(
        metadata.is_file(),
        "run tools/appnotification_probe/build.ps1 first"
    );
    println!("cargo:rerun-if-changed={}", metadata.display());
    let manifest = root.join("probe.manifest");
    println!("cargo:rerun-if-changed={}", manifest.display());
    println!("cargo:rustc-link-arg=/MANIFEST:EMBED");
    println!("cargo:rustc-link-arg=/MANIFESTINPUT:{}", manifest.display());

    windows_bindgen::builder()
        .inputs([metadata])
        .input_default()
        .filter("Microsoft.Windows.AppNotifications.AppNotificationManager")
        .filter("Microsoft.Windows.AppNotifications.AppNotification")
        .filter("Microsoft.Windows.AppNotifications.AppNotificationActivatedEventArgs")
        .filter("Microsoft.Windows.AppNotifications.AppNotificationSetting")
        .write();
}
