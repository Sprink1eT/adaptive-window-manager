//! 复用旧版 21 份场景的工作区、当前几何和硬最小尺寸。只读取合成夹具。
//! 旧版自动叠放、障碍、档位、角色等未进入 #291 输入，仍按旧版口径独立验证。

use std::collections::{BTreeMap, BTreeSet};
use std::hint::black_box;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::Value;
use wm_core::auto_fit_policy::WindowId;
use wm_core::frame_geometry::Rect;
use wm_core::layout::{
    solve_layout, solve_layout_candidates, CandidateSet, LayoutError, LayoutInput, SelectedWindow,
    Size,
};

struct Scenario {
    name: String,
    area: Rect,
    selected: Vec<SelectedWindow>,
}

impl Scenario {
    fn input<'a>(&'a self, stacks: &'a [&'a [WindowId]]) -> LayoutInput<'a> {
        LayoutInput {
            work_area: self.area,
            selected: &self.selected,
            stacks,
        }
    }
}

fn int(value: &Value) -> i32 {
    i32::try_from(value.as_i64().unwrap()).unwrap()
}

fn id(raw: u64) -> WindowId {
    WindowId::new(raw).unwrap()
}

fn rect(value: &Value) -> Rect {
    Rect {
        x: int(&value["x"]),
        y: int(&value["y"]),
        width: int(&value["width"]),
        height: int(&value["height"]),
    }
}

fn read_scenario(path: &Path) -> Scenario {
    let doc: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    let mut selected = doc["windows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|window| window["pinned"].as_bool() != Some(true))
        .map(|window| SelectedWindow {
            id: id(window["hwnd"].as_u64().unwrap()),
            current: rect(&window["current_rect"]),
            minimum: Some(Size {
                width: int(&window["min_size"][0]),
                height: int(&window["min_size"][1]),
            }),
            preferred_size: None,
        })
        .collect::<Vec<_>>();
    selected.sort_unstable_by_key(|window| window.id);
    Scenario {
        name: doc["name"].as_str().unwrap().to_owned(),
        area: rect(&doc["work_area"]),
        selected,
    }
}

fn scenario_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../src/wm/arrange/scenarios")
}

fn check_candidates(request: LayoutInput<'_>, candidates: &CandidateSet) {
    let all = candidates.candidates();
    assert!((1..=3).contains(&all.len()));
    let structures = all
        .iter()
        .map(|candidate| candidate.structure)
        .collect::<BTreeSet<_>>();
    assert_eq!(structures.len(), all.len());
    let groups: BTreeMap<_, _> = request
        .stacks
        .iter()
        .enumerate()
        .flat_map(|(group, members)| members.iter().map(move |&member| (member, group)))
        .collect();
    let box_end = |rect: Rect| {
        (
            i64::from(rect.x) + i64::from(rect.width),
            i64::from(rect.y) + i64::from(rect.height),
        )
    };
    for candidate in all {
        assert_eq!(candidate.placements.len(), request.selected.len());
        for (index, (p, window)) in candidate
            .placements
            .iter()
            .zip(request.selected.iter())
            .enumerate()
        {
            assert_eq!(p.window, window.id);
            let target = p.target;
            let (right, bottom) = box_end(target);
            let (area_right, area_bottom) = box_end(request.work_area);
            let minimum = window.minimum.unwrap();
            assert!(target.width >= minimum.width && target.height >= minimum.height);
            assert!(
                target.x >= request.work_area.x
                    && target.y >= request.work_area.y
                    && right <= area_right
                    && bottom <= area_bottom
            );
            for prior in &candidate.placements[..index] {
                let same_group = groups
                    .get(&p.window)
                    .is_some_and(|group| groups.get(&prior.window) == Some(group));
                if same_group {
                    assert_eq!(target, prior.target);
                } else {
                    let (prior_right, prior_bottom) = box_end(prior.target);
                    assert!(
                        right <= i64::from(prior.target.x)
                            || prior_right <= i64::from(target.x)
                            || bottom <= i64::from(prior.target.y)
                            || prior_bottom <= i64::from(target.y)
                    );
                }
            }
        }
    }
}

#[test]
fn projected_legacy_corpus_preserves_the_single_solution_or_precise_failure() {
    let mut files = std::fs::read_dir(scenario_dir())
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "json")
        })
        .collect::<Vec<_>>();
    files.sort();
    assert_eq!(files.len(), 21);
    for path in files {
        let scenario = read_scenario(&path);
        let input = scenario.input(&[]);
        let results = solve_layout_candidates(input);
        match solve_layout(input) {
            Ok(single) => {
                let results = results.unwrap();
                assert_eq!(
                    results.candidates()[0].placements,
                    single,
                    "{}",
                    scenario.name
                );
                check_candidates(input, &results);
                println!(
                    "{}: {} candidates, complete={}",
                    scenario.name,
                    results.candidates().len(),
                    results.search_complete()
                );
            }
            Err(error @ (LayoutError::NoFeasibleLayout { .. } | LayoutError::SearchLimit)) => {
                assert_eq!(results, Err(error), "{}", scenario.name);
                println!("{}: {error:?}", scenario.name);
            }
            Err(error) => panic!("{}: invalid fixture projection: {error:?}", scenario.name),
        }
    }
}

#[test]
#[ignore = "用 release 构建单独测 p95，避免并行测试干扰"]
fn eight_windows_with_explicit_stacks_p95() {
    let scenario = read_scenario(&scenario_dir().join("17_stress_8_windows.json"));
    assert_eq!(scenario.selected.len(), 8);
    // 原始样例需要旧求解器自动叠放。v0.4 用独立的确认组输入模拟同一批八窗。
    assert_eq!(
        solve_layout_candidates(scenario.input(&[])),
        Err(LayoutError::NoFeasibleLayout {
            unknown_minimum: None
        })
    );
    let terminals = [id(1702), id(1703)];
    let references = [id(1704), id(1705), id(1706), id(1708)];
    let stacks: &[&[WindowId]] = &[&terminals, &references];
    check_p95(&scenario.name, scenario.input(stacks), 1);
}

#[test]
#[ignore = "用 release 构建单独测 p95，避免并行测试干扰"]
fn eight_windows_with_three_distinct_candidates_p95() {
    let selected = (0..8)
        .map(|index| SelectedWindow {
            id: id((index + 1) as u64),
            current: Rect {
                x: index * 100,
                y: 0,
                width: 100,
                height: 560,
            },
            minimum: Some(Size {
                width: 50,
                height: 50,
            }),
            preferred_size: None,
        })
        .collect();
    let scenario = Scenario {
        name: "synthetic_eight_windows_three_structures".into(),
        area: Rect {
            x: 0,
            y: 0,
            width: 800,
            height: 560,
        },
        selected,
    };
    check_p95(&scenario.name, scenario.input(&[]), 3);
}

fn check_p95(name: &str, input: LayoutInput<'_>, count: usize) {
    let expected = solve_layout_candidates(input).unwrap();
    assert!(expected.search_complete());
    assert_eq!(expected.candidates().len(), count);
    check_candidates(input, &expected);

    let mut durations = Vec::new();
    for _ in 0..41 {
        let start = Instant::now();
        let actual = black_box(solve_layout_candidates(black_box(input))).unwrap();
        durations.push(start.elapsed());
        assert_eq!(actual, expected);
    }
    durations.sort_unstable();
    let p95 = durations[(durations.len() * 95).div_ceil(100) - 1];
    println!(
        "{}: 8 windows, {} candidates, {} runs, p95={:.3} ms",
        name,
        expected.candidates().len(),
        durations.len(),
        p95.as_secs_f64() * 1_000.0
    );
    assert!(p95 <= Duration::from_millis(300));
}
