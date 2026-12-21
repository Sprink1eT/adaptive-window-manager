use std::{env, path::PathBuf};

fn main() {
    let root = env::var_os("WINDOWS_APP_SDK_FOUNDATION_METADATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let profile = env::var_os("USERPROFILE").expect("USERPROFILE is required");
            PathBuf::from(profile)
                .join(".nuget/packages/microsoft.windowsappsdk.foundation/2.7.2/metadata")
        });

    let inputs = [
        root.join("Microsoft.Windows.AppNotifications.winmd"),
        root.join("Microsoft.Windows.AppNotifications.Builder.winmd"),
    ];
    for input in &inputs {
        assert!(
            input.is_file(),
            "missing Windows App SDK metadata: {}",
            input.display()
        );
        println!("cargo:rerun-if-changed={}", input.display());
    }

    windows_bindgen::builder()
        .inputs(inputs)
        .input_default()
        .filter("Microsoft.Windows.AppNotifications.AppNotificationManager")
        .filter("Microsoft.Windows.AppNotifications.AppNotification")
        .filter("Microsoft.Windows.AppNotifications.AppNotificationActivatedEventArgs")
        .filter("Microsoft.Windows.AppNotifications.AppNotificationSetting")
        .filter("Microsoft.Windows.AppNotifications.Builder.AppNotificationBuilder")
        .write();
}
