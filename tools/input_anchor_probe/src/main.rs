//! CLI 入口：显式区分纯离线模拟（`--mode offline-sim`）与托管 Windows 实测（`--mode windows-probe`）。

use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;

#[cfg(windows)]
use input_anchor_probe::diagram::{render_comparison_svg, DiagramPanel};
use input_anchor_probe::fixtures::SyntheticTreeShape;
use input_anchor_probe::run_offline_simulation;

#[derive(Clone, Copy, PartialEq, Eq)]
enum RunMode {
    OfflineSim,
    OfflineSimPruned,
    WindowsProbe,
}

struct CliArgs {
    mode: RunMode,
    svg_out: Option<PathBuf>,
    summary_out: Option<PathBuf>,
    print_svg: bool,
}

fn parse_args() -> Result<CliArgs, String> {
    let mut mode: Option<RunMode> = None;
    let mut svg_out: Option<PathBuf> = None;
    let mut summary_out: Option<PathBuf> = None;
    let mut print_svg = false;

    let mut iter = env::args().skip(1);
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--mode" => {
                let val = iter
                    .next()
                    .ok_or_else(|| "missing value after --mode".to_string())?;
                mode = Some(match val.as_str() {
                    "offline-sim" => RunMode::OfflineSim,
                    "offline-sim-pruned" => RunMode::OfflineSimPruned,
                    "windows-probe" => RunMode::WindowsProbe,
                    other => return Err(format!("unsupported --mode: {other}")),
                });
            }
            "--svg-out" => {
                let val = iter
                    .next()
                    .ok_or_else(|| "missing path after --svg-out".to_string())?;
                svg_out = Some(PathBuf::from(val));
            }
            "--summary-out" => {
                let val = iter
                    .next()
                    .ok_or_else(|| "missing path after --summary-out".to_string())?;
                summary_out = Some(PathBuf::from(val));
            }
            "--print-svg" => {
                print_svg = true;
            }
            other => return Err(format!("unknown argument: {other}")),
        }
    }

    let mode = mode.ok_or_else(|| {
        "usage: input-anchor-probe --mode <offline-sim|offline-sim-pruned|windows-probe> [--svg-out <path>] [--summary-out <path>] [--print-svg]"
            .to_string()
    })?;

    Ok(CliArgs {
        mode,
        svg_out,
        summary_out,
        print_svg,
    })
}

fn main() -> ExitCode {
    let args = match parse_args() {
        Ok(a) => a,
        Err(msg) => {
            eprintln!("{msg}");
            return ExitCode::from(2);
        }
    };

    let (report, svg) = match args.mode {
        RunMode::OfflineSim => run_offline_simulation(SyntheticTreeShape::WithContainers),
        RunMode::OfflineSimPruned => {
            run_offline_simulation(SyntheticTreeShape::PrunedStaticContainers)
        }
        RunMode::WindowsProbe => {
            #[cfg(windows)]
            {
                match input_anchor_probe::win_probe::run_windows_probe() {
                    Ok(report) => {
                        let panels: Vec<DiagramPanel> = report
                            .scenarios
                            .iter()
                            .map(|sc| DiagramPanel {
                                scenario_code: sc.id.as_code(),
                                title: sc.id.panel_title(),
                                outcome: sc.outcome.clone(),
                                stats: sc.stats.clone(),
                            })
                            .collect();
                        let svg = render_comparison_svg(
                            report.runtime.execution_mode,
                            report.viewport,
                            &panels,
                        );
                        (report, svg)
                    }
                    Err(err) => {
                        eprintln!("windows-probe refused or failed: {err}");
                        return ExitCode::from(1);
                    }
                }
            }
            #[cfg(not(windows))]
            {
                eprintln!("windows-probe is only supported on Windows hosted runners");
                return ExitCode::from(1);
            }
        }
    };

    if let Some(svg_path) = &args.svg_out {
        if let Err(err) = fs::write(svg_path, &svg) {
            eprintln!("failed to write svg output: {err}");
            return ExitCode::from(1);
        }
    }

    if let Some(summary_path) = &args.summary_out {
        let mut summary = report.to_markdown_summary();
        summary.push_str("\n### Synthetic Comparison Diagram (SVG)\n\n");
        summary.push_str(&svg);
        if let Err(err) = fs::write(summary_path, summary) {
            eprintln!("failed to write summary output: {err}");
            return ExitCode::from(1);
        }
    }

    print!("{}", report.to_sanitized_json());
    if args.print_svg {
        println!("\n--- SVG ---\n{svg}");
    }

    ExitCode::SUCCESS
}
