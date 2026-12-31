// Standalone test-only generator for a single new unpackaged binary in the
// dedicated run directory. Mirrors the identity and display functions at #668.
use wm_core::frame_geometry::Rect;
use wm_core::layout::window_comfort::{evaluate_window_comfort, ComfortInput, DisplayConstraints};

fn hash_normalized_path(normalized: &str) -> (u64, u64) {
    let bytes = normalized.as_bytes();
    let length = bytes.len() as u64;
    let forward = splitmix64(fnv1a(bytes, 0xcbf2_9ce4_8422_2325) ^ length);
    let reversed: Vec<u8> = bytes.iter().rev().copied().collect();
    let backward = splitmix64(fnv1a(&reversed, 0x9e37_79b9_7f4a_7c15) ^ length.rotate_left(32));
    (forward, backward)
}

fn fnv1a(bytes: &[u8], basis: u64) -> u64 {
    let mut hash = basis;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

fn splitmix64(mut value: u64) -> u64 {
    value = value.wrapping_add(0x9e37_79b9_7f4a_7c15);
    value = (value ^ (value >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    value = (value ^ (value >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    value ^ (value >> 31)
}

fn monitor_key_for_device(device_name: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in device_name.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    let mut mixed = hash ^ (device_name.len() as u64).rotate_left(32);
    mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    mixed ^= mixed >> 27;
    mixed = mixed.wrapping_mul(0x94d0_49bb_1331_11eb);
    mixed ^= mixed >> 31;
    format!("mon_{mixed:016x}")
}

fn main() {
    assert_eq!(
        std::env::var("RUNNER_ENVIRONMENT").as_deref(),
        Ok("github-hosted")
    );
    let path = std::env::current_dir().unwrap().join("AwmProbeA.exe");
    let s = path.to_str().unwrap();
    // No path aliases or arbitrary identifiers in this fixed-profile test.
    assert!(s.as_bytes().get(1..3) == Some(b":\\") && path.is_file());
    let (a, b) = hash_normalized_path(&s.to_lowercase());
    let mut args = std::env::args().skip(1);
    let device = monitor_key_for_device(&args.next().unwrap());
    let mut number = || args.next().unwrap().parse::<i32>().unwrap();
    let dpi = number();
    let mut rect = || Rect {
        x: number(),
        y: number(),
        width: number(),
        height: number(),
    };
    let input = ComfortInput {
        work_area: rect(),
        current_frame: rect(),
        dpi: dpi as u32,
        app_min_size: None,
        display_constraints: DisplayConstraints::Unknown,
        preference: Default::default(),
    };
    let r = evaluate_window_comfort(&input).unwrap().recommended_frame;
    assert_ne!(input.current_frame, r);
    println!(
        "app_{a:016x}{b:016x} {device} {} {} {} {}",
        r.x, r.y, r.width, r.height
    );
}
