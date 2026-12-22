//! 几何边界阶段前的有界真实空闲等待（#168 L2，仅夹具）：
//! 只读采样系统最后输入时间戳，建窗之前等真实键鼠静默达标，
//! 绝不注入输入、绝不绕门、绝不失败重试，也不计入适配耗时。

use std::time::{Duration, Instant};

/// 生产打字静默阈值（毫秒，与 `typing_idle_ms` 同口径）。
pub(super) const PRODUCTION_TYPING_IDLE_MS: u32 = 1_000;
/// 静默余量（毫秒）：在生产阈值之上再多等，避免恰踩边界。
pub(super) const IDLE_MARGIN_MS: u32 = 300;
/// 创建边界靶窗前要求的真实静默时长（毫秒）。
pub(super) const REQUIRED_IDLE_MS: u32 = PRODUCTION_TYPING_IDLE_MS + IDLE_MARGIN_MS;
/// 空闲等待上限：超时直接判该检查失败，不继续建窗。
pub(super) const IDLE_WAIT_TIMEOUT: Duration = Duration::from_secs(5);
/// 轮询间隔（毫秒级短歇，仅控制采样频率）。
pub(super) const IDLE_POLL_INTERVAL: Duration = Duration::from_millis(50);

#[repr(C)]
#[derive(Default)]
struct LastInputInfo {
    cb_size: u32,
    dw_time: u32,
}

#[link(name = "user32")]
extern "system" {
    fn GetLastInputInfo(info: *mut LastInputInfo) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn GetTickCount64() -> u64;
}

pub(super) fn tick_ms() -> u64 {
    unsafe { GetTickCount64() }
}

/// 一次空闲等待的脱敏报告（仅毫秒与布尔，查询失败由调用方显式标示）。
pub(super) struct IdleWaitReport {
    pub(super) satisfied: bool,
    pub(super) waited_ms: u64,
    pub(super) age_ms: Option<u32>,
    pub(super) timed_out: bool,
    pub(super) query_failed: bool,
}

/// 只读采样距最后输入的毫秒龄（失败为 `None`）；与生产同口径以
/// `GetTickCount64` 低 32 位对 `dwTime` 做 `wrapping_sub`，天然处理回绕。
pub(super) fn last_input_age_ms() -> Option<u32> {
    let last = last_input_tick()?;
    let now = tick_ms();
    Some((now as u32).wrapping_sub(last))
}

/// 只在内存中比较时间戳，托管检查用它检测采样之间是否出现输入。
pub(super) fn last_input_tick() -> Option<u32> {
    let mut info = LastInputInfo {
        cb_size: u32::try_from(std::mem::size_of::<LastInputInfo>()).unwrap_or(0),
        dw_time: 0,
    };
    if unsafe { GetLastInputInfo(std::ptr::from_mut(&mut info)) } == 0 {
        return None;
    }
    Some(info.dw_time)
}

/// 可选毫秒龄的脱敏文本（缺失记 `none`，绝不伪造数值）。
pub(super) fn format_age_ms(age: Option<u32>) -> String {
    match age {
        Some(number) => number.to_string(),
        None => "none".to_owned(),
    }
}

/// 有界等待真实静默达标：立即采样起轮询，达标即返回；超时如实报告，
/// 由调用方判失败（绝不在此处重试、注入或放宽要求）。
pub(super) fn wait_real_idle(required_ms: u32, timeout: Duration) -> IdleWaitReport {
    let started = Instant::now();
    let mut last_age: Option<u32> = None;
    let mut last_failed: bool;
    loop {
        match last_input_age_ms() {
            Some(age) => {
                last_age = Some(age);
                last_failed = false;
                if age >= required_ms {
                    return IdleWaitReport {
                        satisfied: true,
                        waited_ms: elapsed_ms(started),
                        age_ms: Some(age),
                        timed_out: false,
                        query_failed: false,
                    };
                }
            }
            None => {
                last_failed = true;
            }
        }
        let waited = started.elapsed();
        if waited >= timeout {
            return IdleWaitReport {
                satisfied: false,
                waited_ms: elapsed_ms(started),
                age_ms: last_age,
                timed_out: true,
                query_failed: last_failed,
            };
        }
        let remaining = timeout - waited;
        std::thread::sleep(IDLE_POLL_INTERVAL.min(remaining));
    }
}

fn elapsed_ms(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}
