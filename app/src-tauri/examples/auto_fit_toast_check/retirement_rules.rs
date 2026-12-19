//! 固定 WebView2 回执关联和进程退出结论的无窗规则。

use super::run_verdict::{FAIL, PASS, PHASE_UNVERIFIED, UNVERIFIED};

pub(crate) struct BrowserExitProof(Vec<(u32, bool)>);

impl BrowserExitProof {
    pub(crate) fn new(pids: Vec<u32>) -> Self {
        Self(pids.into_iter().map(|pid| (pid, false)).collect())
    }

    pub(crate) fn record(
        &mut self,
        slot: usize,
        pid: u32,
        normal: bool,
        in_window: bool,
    ) -> Result<bool, &'static str> {
        let (_, seen) = self
            .0
            .get_mut(slot)
            .filter(|entry| entry.0 == pid)
            .ok_or("webview_exit_unmatched")?;
        if !in_window {
            return Err("webview_exit_out_of_window");
        }
        if !normal {
            return Err("webview_exit_abnormal");
        }
        *seen = true;
        Ok(self.0.iter().all(|entry| entry.1))
    }
}

pub(crate) fn retired_code(phase: i32, loop_exited: bool, retired: bool, cancelled: bool) -> i32 {
    match (phase, loop_exited && retired, cancelled) {
        (PASS | FAIL | PHASE_UNVERIFIED, true, false) => phase,
        (PASS | FAIL | PHASE_UNVERIFIED, true, true) => PHASE_UNVERIFIED,
        _ => UNVERIFIED,
    }
}

pub(crate) fn can_retire_empty(phase: i32, inventory_empty: bool) -> bool {
    matches!(phase, FAIL | PHASE_UNVERIFIED) && inventory_empty
}

pub(crate) fn empty_inventory_code(phase: i32, loop_exited: bool, profile_empty: bool) -> i32 {
    if can_retire_empty(phase, profile_empty) && loop_exited {
        phase
    } else {
        UNVERIFIED
    }
}

pub(crate) fn confirmed_empty_exit(
    inventory_empty: bool,
    loop_exited: bool,
    cancelled: bool,
) -> bool {
    inventory_empty && loop_exited && !cancelled
}

pub(crate) const PHASE_FINISHED: i32 = 10;
pub(crate) const RETIREMENT_FINISHED: i32 = 11;

pub(crate) enum ExitRequest {
    Process(Option<i32>),
    WindowClose,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum RetirementSignal {
    Start,
    Finish,
    Cancel,
}

pub(crate) fn retirement_signal(
    requested: ExitRequest,
    phase_started: bool,
    proof_ready: bool,
) -> RetirementSignal {
    match requested {
        ExitRequest::Process(Some(PHASE_FINISHED)) if !phase_started => RetirementSignal::Start,
        ExitRequest::Process(Some(RETIREMENT_FINISHED)) if phase_started && proof_ready => {
            RetirementSignal::Finish
        }
        _ => RetirementSignal::Cancel,
    }
}
