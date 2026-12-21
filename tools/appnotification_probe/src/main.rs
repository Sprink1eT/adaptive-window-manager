#[allow(
    dead_code,
    non_snake_case,
    non_upper_case_globals,
    clippy::type_complexity
)]
mod bindings {
    include!(concat!(env!("OUT_DIR"), "/bindings.rs"));
}

use bindings::{AppNotification, AppNotificationManager, AppNotificationSetting};
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const TAG: &str = "awm283";
const GROUP: &str = "probe";
const TIMEOUT: Duration = Duration::from_secs(40);

fn show_requested(args: &[std::ffi::OsString]) -> Result<Option<bool>> {
    match args {
        [] => Ok(None),
        [mode] if mode == "--register" => Ok(Some(false)),
        [mode] if mode == "--show" => Ok(Some(true)),
        _ => Err("expected --register or --show".into()),
    }
}

fn acquire_instance(path: &std::path::Path) -> std::io::Result<std::fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    // 只创建新文件，最后一个句柄关闭时由 Windows 删除，已有文件一律不动。
    const FILE_FLAG_DELETE_ON_CLOSE: u32 = 0x0400_0000;
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .share_mode(0)
        .custom_flags(FILE_FLAG_DELETE_ON_CLOSE)
        .open(path)
}

fn main() -> Result<()> {
    if !AppNotificationManager::IsSupported()? {
        return Err("AppNotificationManager unsupported".into());
    }
    println!("supported=true");
    let args = std::env::args_os().skip(1).collect::<Vec<_>>();
    let Some(show) = show_requested(&args)? else {
        return Ok(());
    };

    // 同路径共用 SDK 身份，第二个进程不能注销仍在等点击的第一个进程。
    let path = std::env::current_exe()?.with_extension("instance");
    let _instance = acquire_instance(&path)
        .map_err(|error| format!("cannot acquire exclusive probe instance: {error}"))?;
    let manager = AppNotificationManager::Default()?;
    println!("manager=ok");
    let (sender, receiver) = mpsc::sync_channel(1);
    // 只验本进程本轮最新通知的按钮，正文、旧通知及未知参数均不当作点击成功。
    let expected = format!(
        "undo-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)?
            .as_nanos()
    );
    let button = expected.clone();
    let _activation = manager.NotificationInvoked(move |_, args| {
        let valid = args
            .ok()
            .and_then(|a| a.Argument())
            .is_ok_and(|value| value == button);
        let _ = sender.try_send(valid);
    })?;
    println!("handler=ok");

    let result = (|| -> Result<()> {
        manager.Register()?;
        println!("registered=true");
        let setting = manager.Setting()?;
        println!("setting={}", setting.0);
        let count = manager.GetAllAsync()?.join()?.Size()?;
        println!("initial_history={count}");
        if show {
            if setting != AppNotificationSetting::Enabled {
                return Err("notifications disabled".into());
            }
            if count != 0 {
                return Err("unexpected history before probe".into());
            }
            let outcome = exercise(&manager, &expected, receiver);
            let cleanup = remove(&manager, true);
            println!("history_cleanup={cleanup:?}");
            cleanup?;
            outcome?;
        }
        Ok(())
    })();
    // 即使发送、回读或等待失败也要回收探针注册。UnregisterAll 已包含 Unregister。
    if let Err(error) = &result {
        eprintln!("probe_failed={error}");
    }
    let cleanup = manager.UnregisterAll();
    println!("unregister_all={cleanup:?}");
    cleanup?;
    result
}

fn exercise(
    manager: &AppNotificationManager,
    expected: &str,
    receiver: mpsc::Receiver<bool>,
) -> Result<()> {
    let deadline = Instant::now() + TIMEOUT;
    let expiration = (SystemTime::now() + TIMEOUT).try_into()?;
    // 前两次只进入探针历史。先验证单 tag 删除，再观察同 tag/group 替换。
    for (step, intent) in ["remove", "stale", expected].iter().enumerate() {
        let grouped = step != 0;
        let xml = format!(
            r#"<toast launch="open"><visual><binding template="ToastGeneric"><text>适窗通知测试</text><text>点击“测试撤销”验证回调，不会改动窗口。</text></binding></visual><actions><action content="测试撤销" arguments="{intent}"/></actions><audio silent="true"/></toast>"#
        );
        let notification = AppNotification::CreateInstance(&xml)?;
        notification.SetTag(TAG)?;
        if grouped {
            notification.SetGroup(GROUP)?;
        }
        notification.SetSuppressDisplay(step < 2)?;
        notification.SetExpiration(expiration)?;
        manager.Show(&notification)?;
        if notification.Id()? == 0 {
            return Err("no notification id".into());
        }
        let history = manager.GetAllAsync()?.join()?;
        if history.Size()? != 1 {
            return Err("expected exactly one history entry".into());
        }
        let entry = history.GetAt(0)?;
        if entry.Tag()? != TAG
            || entry.Group()? != if grouped { GROUP } else { "" }
            || !entry
                .Payload()?
                .contains(&format!(r#"arguments="{intent}""#))
        {
            return Err("wrong notification in history".into());
        }
        println!("verified_step={step}");
        if !grouped {
            remove(manager, false)?;
            println!("removed_by_tag=true");
        }
    }

    match receiver.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
        Ok(true) => println!("activated=undo"),
        Ok(false) => return Err("unexpected activation".into()),
        Err(_) => return Err("no verified click".into()),
    }
    Ok(())
}

fn remove(manager: &AppNotificationManager, grouped: bool) -> Result<()> {
    if grouped {
        manager.RemoveByTagAndGroupAsync(TAG, GROUP)?.join()?;
    }
    manager.RemoveByTagAsync(TAG)?.join()?;
    if manager.GetAllAsync()?.join()?.Size()? != 0 {
        return Err("probe history not empty".into());
    }
    Ok(())
}

#[test]
fn only_a_single_explicit_show_flag_can_send() {
    assert_eq!(show_requested(&[]).unwrap(), None);
    assert_eq!(show_requested(&["--register".into()]).unwrap(), Some(false));
    assert_eq!(show_requested(&["--show".into()]).unwrap(), Some(true));
    assert!(show_requested(&["--show".into(), "--register".into()]).is_err());
    assert!(show_requested(&["----AppNotificationActivated:".into()]).is_err());
}

#[test]
fn concurrent_registration_is_excluded_until_the_first_handle_closes() {
    let path = std::env::current_exe()
        .unwrap()
        .with_extension(format!("test-instance-{}", std::process::id()));
    let first = acquire_instance(&path).unwrap();
    assert!(acquire_instance(&path).is_err());
    drop(first);
    assert!(!path.exists());
    drop(acquire_instance(&path).unwrap());
    assert!(!path.exists());
}
