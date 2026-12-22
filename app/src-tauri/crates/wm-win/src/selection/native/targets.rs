//! 显式验收仅使用启动前由外部持锁夹具给出的靶窗。绝不靠标题、前台或 PID 猜目标。
use super::{Error, HWND};
use crate::window_snapshot::{read_window_snapshot, WindowIdentity};

use windows::core::w;
use windows::Win32::UI::WindowsAndMessaging::GetPropW;

pub(super) struct Targets(Vec<(WindowIdentity, u32)>);
fn stamp(hwnd: HWND) -> usize {
    unsafe { GetPropW(hwnd, w!("AdaptiveWM.SelectionCheck")).0 as usize }
}

impl Targets {
    pub fn bind(raw: &str) -> Result<Self, Error> {
        let expected = parse(raw).ok_or(Error::Interrupted)?;
        let mut ids = vec![];
        for (slot, pid, thread, birth, mark) in expected {
            let hwnd = HWND(slot as _);
            if stamp(hwnd) != mark as usize {
                return Err(Error::Interrupted);
            }
            let id = read_window_snapshot(hwnd)
                .map_err(|_| Error::Interrupted)?
                .identity;
            if !id.matches_owner(pid, thread, birth)
                || pid == std::process::id()
                || stamp(hwnd) != mark as usize
            {
                return Err(Error::Interrupted);
            }
            ids.push((id, mark));
        }
        Ok(Self(ids))
    }
    pub fn contains(&self, hwnd: HWND) -> bool {
        self.0
            .iter()
            .any(|(id, mark)| id.hwnd() == hwnd && stamp(hwnd) == *mark as usize)
    }
    pub fn accepts(&self, id: WindowIdentity) -> bool {
        self.accepts_with(id, stamp)
    }
    fn accepts_with(&self, id: WindowIdentity, read: impl Fn(HWND) -> usize) -> bool {
        self.0
            .iter()
            .any(|&(known, mark)| known == id && read(id.hwnd()) == mark as usize)
    }
    pub fn revoke(&mut self, hwnd: HWND) {
        self.0.retain(|(id, _)| id.hwnd() != hwnd);
    }
}

type Grant = (usize, u32, u32, u64, u32);
fn parse(raw: &str) -> Option<Vec<Grant>> {
    if raw.len() > 1500 {
        return None;
    }
    let mut out = vec![];
    for row in raw.split('|') {
        let mut cols = row.split(',');
        let slot: usize = cols.next()?.parse().ok()?;
        let pid: u32 = cols.next()?.parse().ok()?;
        let thread: u32 = cols.next()?.parse().ok()?;
        let birth: u64 = cols.next()?.parse().ok()?;
        let mark: u32 = cols.next()?.parse().ok()?;
        if cols.next().is_some()
            || !(1..=i32::MAX as u32).contains(&mark)
            || slot == 0
            || pid == 0
            || thread == 0
            || birth == 0
            || out.iter().any(|&(h, _, _, _, m)| h == slot || m == mark)
        {
            return None;
        }
        out.push((slot, pid, thread, birth, mark));
    }
    (2..=16).contains(&out.len()).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn incomplete_duplicate_or_unbounded_grants_are_rejected() {
        for bad in [
            "",
            "1,2,3,4,5|2,3,4,5,5",
            "1,2,3,4,5|1,2,3,4,6",
            "1,2,3,4,5|2,3,4,5,0",
            "1,2,3,4",
            "1,2,3,4|1,3,4,5",
            "1,2,3,4|2,3,4,0",
            "1,2,3,4|2,3,4,5,6",
        ] {
            assert!(parse(bad).is_none());
        }
        assert_eq!(parse("1,2,3,4,5|2,3,4,5,6").unwrap().len(), 2);
        assert!(parse(
            &(1..=17)
                .map(|i| format!("{i},2,3,4,{i}"))
                .collect::<Vec<_>>()
                .join("|")
        )
        .is_none());
    }
    #[test]
    fn reused_slot_permanently_loses_access_even_if_owner_matches() {
        let id = WindowIdentity::for_test(1, 2, 3, 4);
        let mut targets = Targets(vec![(id, 1)]);
        assert!(targets.accepts_with(id, |_| 1));
        assert!(!targets.accepts_with(WindowIdentity::for_test(1, 2, 3, 5), |_| 1));
        assert!(!targets.accepts_with(id, |_| 2));
        targets.revoke(id.hwnd());
        assert!(!targets.accepts_with(id, |_| 1));
    }
}
