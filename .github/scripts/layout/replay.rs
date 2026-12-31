//! Portable validation of immutable feature records. No dependency on a UI library.
mod bridge;
mod envelope;
mod predict;
use predict::*;
use std::io::{self, BufRead};
fn main() {
    let mut q = Input::default();
    let mut goals = vec![];
    let mut style = None;
    let mut answers: Vec<[i32; 6]> = vec![];
    for line in io::stdin().lock().lines() {
        let s = line.unwrap();
        let mut e = s.split_whitespace();
        assert_eq!(e.next(), Some("LAB"));
        let tag = e.next().unwrap();
        let a = e.map(|s| s.parse::<i32>().unwrap()).collect::<Vec<_>>();
        match tag {
            "COLD" => {
                assert_eq!(q.size, [0; 2]);
                q.size = a[..2].try_into().unwrap();
                q.scalar = a[2..13].try_into().unwrap();
                q.cols = a[13..].to_vec()
            }
            "GROUP" => {
                assert_eq!(q.areas.len(), a[0] as usize);
                let cell = &a[6..];
                assert_eq!(cell.len() % 4, 0);
                q.areas.push(Zone {
                    kind: a[1],
                    bound: a[2..6].try_into().unwrap(),
                    cells: cell
                        .chunks_exact(4)
                        .map(|v| v.try_into().unwrap())
                        .collect(),
                })
            }
            "ASK" => {
                assert_eq!(a[0], answers.len() as i32);
                answers.push(a[3..].try_into().unwrap())
            }
            "METRICS" => {
                assert!(style.is_none());
                style = Some(a[..].try_into().unwrap())
            }
            "GOAL" => {
                assert_eq!(goals.len(), a[0] as usize);
                goals.push(a[1..].try_into().unwrap())
            }
            _ => panic!("Only pre-resize features are permitted"),
        }
    }
    assert!(q.size[0] > 0 && !goals.is_empty());
    let mut v = freeze(&q, &goals);
    if let Some(style) = style {
        if answers.is_empty() {
            answers.resize(goals.len(), [-1; 6])
        }
        v.extend(bridge::predictions(&q, &goals, style, &answers))
    }
    if std::env::args().nth(1).as_deref() == Some("--adjacent") {
        let mut expected = [q.size; 19];
        envelope::refine(&q, &mut expected);
        assert_eq!(&expected[10..14], &goals[10..14]);
    }
    v.extend(envelope::forecasts(&q, &goals));
    for l in v.into_iter().chain(predict(&q, &goals)) {
        println!("{l}")
    }
}
