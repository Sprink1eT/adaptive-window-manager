//! 在 DPI 初始化、单实例检查和启动任一托盘之前，先排除混用的独占入口。
#[derive(Debug, PartialEq, Eq)]
pub enum Entry {
    Tauri,
    SmartTray,
    TrialTray,
    SelectionCheck,
    Reject,
}

pub fn entry(args: &[String]) -> Entry {
    if args.len() == 3 && args[1] == "--smart-tray" && args[2] == "--trial" {
        return Entry::TrialTray;
    }
    for arg in args.iter().skip(1) {
        let exclusive = match arg.as_str() {
            "--smart-tray" => Entry::SmartTray,
            "--trial" => Entry::Reject,
            arg if arg.starts_with("--trial=") => Entry::Reject,
            "--selection-check" => Entry::SelectionCheck,
            _ => continue,
        };
        return if args.len() == 2 {
            exclusive
        } else {
            Entry::Reject
        };
    }
    Entry::Tauri
}

#[cfg(test)]
mod tests {
    use super::*;

    fn classify(line: &str) -> Entry {
        entry(
            &line
                .split_whitespace()
                .map(String::from)
                .collect::<Vec<_>>(),
        )
    }

    #[test]
    fn ordinary_startup_stays_with_tauri() {
        for line in [
            "app",
            "app --autostart",
            "app --m1-acceptance-demo",
            "app --autostart --m1-acceptance-demo",
            "app --smart-tray=false",
            "--smart-tray",
        ] {
            assert_eq!(classify(line), Entry::Tauri, "{line}");
        }
    }

    #[test]
    fn trial_uses_only_the_explicit_tray_pair() {
        assert_eq!(classify("app --smart-tray --trial"), Entry::TrialTray);
        for line in [
            "app --trial",
            "app --trial=true",
            "app --trial --smart-tray",
            "app --selection-check --trial",
            "app --smart-tray --trial --trial",
            "app --smart-tray --smart-tray --trial",
            "app --smart-tray --trial --autostart",
            "app --m1-acceptance-demo --smart-tray --trial",
            "app --smart-tray --trial --selection-check",
        ] {
            assert_eq!(classify(line), Entry::Reject, "{line}");
        }
        let standard = include_str!("../../SmartTray.cmd");
        let trial = include_str!("../../TrySmartTray.cmd");
        assert!(trial
            .trim_end()
            .ends_with(r#"start "" "%~dp0AdaptiveWM.exe" --smart-tray --trial"#));
        assert_eq!(
            trial,
            standard.replace(" --smart-tray", " --smart-tray --trial")
        );
    }

    #[test]
    fn exclusive_modes_require_a_single_explicit_argument() {
        assert_eq!(classify("app --smart-tray"), Entry::SmartTray);
        assert_eq!(classify("app --selection-check"), Entry::SelectionCheck);
        for flag in ["--smart-tray", "--selection-check"] {
            for extra in [
                "--smart-tray",
                "--selection-check",
                "--autostart",
                "--m1-acceptance-demo",
                "--acceptance-demo",
                "other",
            ] {
                for line in [format!("app {flag} {extra}"), format!("app {extra} {flag}")] {
                    assert_eq!(classify(&line), Entry::Reject, "{line}");
                }
            }
        }
    }
}
