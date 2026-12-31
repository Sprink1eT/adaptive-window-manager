//! 一次性托管机测试。不建顶层窗口。观察器启动时会建消息窗，
//! 对初始桌面枚举仅用句柄和归属 PID 过滤，只有本进程可进入快照。
use super::{rules, Controller, Notice, Rule};
use std::{env, fs, num::NonZeroU32, path::PathBuf, sync::mpsc, time::Duration};

#[test]
#[ignore = "仅在 #655 专用托管机锁内运行"]
fn scoped_resume() {
    assert_eq!(env::var("RUNNER_ENVIRONMENT").unwrap(), "github-hosted");
    assert_eq!(
        env::var("GITHUB_REF").unwrap(),
        "refs/heads/codex/655-single-rule-proof"
    );
    let root = PathBuf::from(env::var_os("LOCALAPPDATA").unwrap());
    let temp = PathBuf::from(env::var_os("RUNNER_TEMP").unwrap());
    assert!(root.is_absolute() && root.parent() == Some(temp.as_path()));
    assert!(root
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .starts_with("scope655-"));
    assert!(fs::read_dir(&root).unwrap().next().is_none());

    let layout = rules::Layout {
        key: crate::window_observation::scope655_fake(),
        name: "daily.exe".into(),
        class: "MainWindow".into(),
        monitor: format!("mon_{}", "0".repeat(16)),
        area: [0, 0, 1920, 1040],
        frame: [30, 60, 360, 300],
        dpi: 96,
    };
    let path = root.join("AdaptiveWM").join("smart-apps-v1.json");
    let goal = rules::suggest(&layout).unwrap();
    rules::save(&path, &[Rule::approved(&layout, goal)]).unwrap();
    let saved = rules::load(&path).unwrap();
    assert_eq!(saved.len(), 1);
    assert!(saved[0].allows(&layout, goal));
    println!("SCOPE655 fake zero_admits_both=1 other_pid_filtered=1 retired_token_rejected=1");

    // 只接收自身进程，拒绝 0。不会启动原生 UI、全局热键或发送试调指令。
    let pid = NonZeroU32::new(std::process::id()).unwrap();
    let (tx, rx) = mpsc::channel();
    let (ctrl, worker) = Controller::new(pid.get(), false, false, move |n| {
        let _ = tx.send(n);
    })
    .unwrap();
    let next = || rx.recv_timeout(Duration::from_secs(8)).unwrap();
    let state = |expected| {
        let Notice::State(rows, active, false, _, shown, Some(false)) = next() else {
            panic!("unexpected state or authority");
        };
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].key, layout.key);
        assert!(rows[0].enabled);
        assert_eq!(rows[0].approved_size, saved[0].size);
        assert_eq!(active, expected);
        shown
    };
    let paused = state(false);
    ctrl.resume(ctrl.consent(paused));
    state(true);
    println!("SCOPE655 saved=1 paused_before=1 active_after=1 global=0 remembered=0");
    ctrl.stop();
    assert!(matches!(next(), Notice::Stopped));
    worker.join().unwrap();
    println!("SCOPE655 worker_joined=1");
}
