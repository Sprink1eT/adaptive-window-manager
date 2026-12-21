#![allow(dead_code, non_snake_case, non_upper_case_globals)]

mod bindings {
    include!(concat!(env!("OUT_DIR"), "/bindings.rs"));
}

use bindings::{AppNotification, AppNotificationManager};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("binding=ok");
    let supported = AppNotificationManager::IsSupported()?;
    println!("supported={supported}");

    if std::env::args().nth(1).as_deref() != Some("--show") {
        println!("runtime=skipped (pass --show for Register/Show/Unregister)");
        return Ok(());
    }
    if !supported {
        return Err("AppNotificationManager reports unsupported".into());
    }

    let manager = AppNotificationManager::Default()?;
    println!("manager=ok");
    let _activation = manager.NotificationInvoked(|_, _args| {
        println!("activated=true");
    })?;
    println!("handler=ok");
    manager.Register()?;
    println!("registered=true");

    let notification = AppNotification::CreateInstance(
        r#"<toast launch="adaptivewm://probe"><visual><binding template="ToastGeneric"><text>AdaptiveWM notification probe</text><text>Click this notification to test activation.</text></binding></visual></toast>"#,
    )?;
    notification.SetTag("adaptivewm-probe")?;
    notification.SetGroup("adaptivewm")?;
    manager.Show(&notification)?;
    println!("shown=true");
    println!("press Enter after clicking the notification, or to continue cleanup");
    let mut input = String::new();
    std::io::stdin().read_line(&mut input)?;
    manager.UnregisterAll()?;
    manager.Unregister()?;
    println!("cleanup=ok");
    Ok(())
}
