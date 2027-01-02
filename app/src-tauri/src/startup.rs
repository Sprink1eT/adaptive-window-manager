//! 在 DPI 初始化、单实例检查和启动任一托盘之前，先排除混用的独占入口。
#[derive(Debug, PartialEq, Eq)]
pub enum Entry {
    Tauri,
    SmartTray,
    Login,
    SelectionCheck,
    Reject,
}

pub fn entry(args: &[String]) -> Entry {
    for arg in args.iter().skip(1) {
        let exclusive = match arg.as_str() {
            "--smart-tray-login" => Entry::Login,
            "--smart-tray" => Entry::SmartTray,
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
    fn exclusive_modes_require_a_single_explicit_argument() {
        assert_eq!(classify("app --smart-tray"), Entry::SmartTray);
        assert_eq!(classify("app --selection-check"), Entry::SelectionCheck);
        assert_eq!(classify("app --smart-tray-login"), Entry::Login);
        for flag in ["--smart-tray", "--smart-tray-login", "--selection-check"] {
            for extra in [
                "--smart-tray",
                "--smart-tray-login",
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
