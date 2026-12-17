#[cfg(windows)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use std::io::Read;
    use wm_win::window_observation::replay::Trace;

    let mut args = std::env::args_os().skip(1);
    let Some(path) = args.next().filter(|_| args.next().is_none()) else {
        return Err("需要一个本机轨迹文件".into());
    };
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .map_err(|_| "无法打开本机轨迹")?
        .take(2 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "无法读取本机轨迹")?;
    let trace = Trace::read_json(&bytes).map_err(|_| "轨迹格式无效")?;
    let result = trace.replay().map_err(|_| "轨迹时序或代次无效")?;
    println!(
        "end={:?} evidence_complete={}",
        result.end, result.evidence_complete
    );
    for decision in result.decisions {
        println!(
            "step={} generation={} reason={}",
            decision.step, decision.generation, decision.reason
        );
    }
    Ok(())
}

#[cfg(not(windows))]
fn main() {
    eprintln!("请在 Windows 的无桌面会话执行");
    std::process::exit(1);
}
