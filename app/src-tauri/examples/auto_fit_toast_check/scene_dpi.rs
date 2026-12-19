pub(crate) fn verify(expected: i32, actual: Option<i32>) -> Result<(), &'static str> {
    match actual {
        Some(actual) if actual == expected => Ok(()),
        Some(_) => Err("scene_dpi_mismatch"),
        None => Err("scene_dpi_unverified"),
    }
}

pub(super) fn parse(args: &mut Vec<String>) -> Result<i32, &'static str> {
    let Some(index) = args.iter().position(|arg| arg.starts_with("--dpi=")) else {
        return Ok(96);
    };
    let value = args.remove(index);
    if args.iter().any(|arg| arg.starts_with("--dpi=")) {
        return Err("scene_dpi_option_repeated");
    }
    match value.as_str() {
        "--dpi=96" => Ok(96),
        "--dpi=120" => Ok(120),
        "--dpi=144" => Ok(144),
        _ => Err("scene_dpi_option_invalid"),
    }
}

fn report(stage: &str, expected: i32, actual: Option<i32>) -> Result<(), &'static str> {
    println!("OBSERVED stage=dpi_admission gate={stage} expected={expected} actual={actual:?}");
    verify(expected, actual)
}

pub(super) fn primary(expected: i32) -> Result<(), &'static str> {
    let actual = wm_win::monitor::primary_monitor_info()
        .ok()
        .and_then(|monitor| monitor.dpi);
    report("primary", expected, actual)
}

pub(super) fn owned(
    stage: &str,
    hwnd: usize,
    identity: &wm_win::window_snapshot::WindowIdentity,
    expected: i32,
) -> Result<(), &'static str> {
    let raw = windows::Win32::Foundation::HWND(hwnd as *mut _);
    let actual = wm_win::monitor::window_monitor_info(raw, identity)
        .ok()
        .and_then(|monitor| monitor.dpi);
    report(stage, expected, actual)
}

#[cfg(test)]
mod tests {
    use super::{parse, verify};

    #[test]
    fn accepts_only_the_supported_explicit_dpi_options() {
        let args = |options: &[&str]| {
            options
                .iter()
                .map(|arg| arg.to_string())
                .collect::<Vec<_>>()
        };
        for (option, dpi) in [("--dpi=96", 96), ("--dpi=120", 120), ("--dpi=144", 144)] {
            let mut command = args(&["--start-stack", option, "--allow-undo"]);
            assert_eq!(parse(&mut command), Ok(dpi));
            assert_eq!(command, ["--start-stack", "--allow-undo"]);
        }
        assert_eq!(parse(&mut args(&[])), Ok(96));
        assert_eq!(
            parse(&mut args(&["--dpi=168"])),
            Err("scene_dpi_option_invalid")
        );
        assert_eq!(
            parse(&mut args(&["--dpi=96", "--dpi=144"])),
            Err("scene_dpi_option_repeated")
        );
    }

    #[test]
    fn wrong_dpi_does_not_reach_seating_or_writes() {
        for stage in ["entry", "target"] {
            assert_eq!(verify(96, Some(144)), Err("scene_dpi_mismatch"), "{stage}");
            assert_eq!(verify(96, None), Err("scene_dpi_unverified"), "{stage}");
        }
        for dpi in [96, 120, 144] {
            assert_eq!(verify(dpi, Some(dpi)), Ok(()));
        }
    }
}
