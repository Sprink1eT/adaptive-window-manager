//! Isolated test driver only. Select blank tabs and focus a non-password field.
//! No invocation, value access, typed input, synthetic pointer or system shortcut.
use super::*;
use crate::platform::pause;
impl Com {
    unsafe fn live(&self, k: usize) -> Option<i32> {
        let f: unsafe extern "system" fn(P, *mut i32) -> i32 = mem::transmute(self.slot(k));
        let mut v = 0;
        (f(self.0, &mut v) >= 0).then_some(v)
    }
    unsafe fn action(&self) -> bool {
        // Slot 3: IUIAutomationSelectionItemPattern::Select or IUIAutomationElement::SetFocus.
        let f: unsafe extern "system" fn(P) -> i32 = mem::transmute(self.slot(3));
        f(self.0) >= 0
    }
    unsafe fn selection(&self) -> Option<Com> {
        let f: unsafe extern "system" fn(P, i32, *const u8, *mut P) -> i32 =
            mem::transmute(self.slot(14));
        let iid = [
            0x6a, 0xa6, 0xef, 0xa8, 0xda, 0x0f, 0x1a, 0x42, 0x91, 0x94, 0x38, 0x02, 0x1f, 0x35,
            0x78, 0xea,
        ];
        let mut p = ptr::null_mut();
        if f(self.0, 10010, iid.as_ptr(), &mut p) < 0 || p.is_null() {
            None
        } else {
            Some(Com(p))
        }
    }
}
impl Snapshot {
    pub fn drive(
        &self,
        action: i32,
        pid: u32,
        size: [i32; 2],
        check: impl Fn() -> Result<()>,
    ) -> Result<Outcome> {
        let ns = &self.tree.nodes;
        // Only the case driver logs these exclusion codes. They never enter the predictor.
        let diag = |code: u8| {
            if action == 4 {
                println!("LAB FOCUS {code}")
            }
        };
        if self.tree.cut || !matches!(action, 3 | 4) {
            diag(1);
            return Ok(Outcome::default());
        }
        let visible = |i: usize| ns[i].framed(size);
        let tab = |i: usize| {
            ns[i].role == 50019
                && visible(i)
                && ancestors(ns, i).skip(1).any(|k| ns[k].role == 50018)
        };
        if (1..ns.len()).filter(|&i| tab(i)).count() < 2 {
            diag(2);
            return Ok(Outcome::default());
        }
        let targets: Vec<_> = (1..ns.len())
            .filter(|&i| {
                if action == 3 {
                    tab(i) && ns[i].selected == 0
                } else {
                    ns[i].role == 50004
                        && visible(i)
                        && !ancestors(ns, i).any(|j| ns[j].role == 50030)
                }
            })
            .collect();
        if targets.is_empty() || (action == 4 && targets.len() != 1) {
            diag(if targets.is_empty() { 3 } else { 4 });
            return Ok(Outcome::default());
        }
        let i = targets[0];
        let control = &self.all[i];
        check()?;
        unsafe {
            let safe = || {
                control.live(20) == Some(pid as i32)
                    && control.live(21) == Some(ns[i].role)
                    && control.live(28) == Some(1)
                    && control.live(38) == Some(0)
            };
            if !safe() {
                diag(5);
                return Ok(Outcome::default());
            }
            if action == 4 {
                if control.live(35) != Some(0) {
                    diag(6);
                    return Ok(Outcome::default());
                }
                if control.live(27) != Some(1) {
                    diag(7);
                    return Ok(Outcome::default());
                }
                match control.live(26) {
                    Some(0) => diag(0),
                    Some(1) => {
                        diag(8);
                        return Ok(Outcome::default());
                    }
                    _ => {
                        diag(9);
                        return Ok(Outcome::default());
                    }
                }
                check()?;
                let ack = control.action();
                pause(100);
                check()?;
                return Ok(Outcome::attempted(
                    ack,
                    safe() && control.live(26) == Some(1),
                ));
            }
            let Some(pattern) = control.selection() else {
                return Ok(Outcome::default());
            };
            if pattern.live(6) != Some(0) {
                return Ok(Outcome::default());
            }
            check()?;
            let ack = pattern.action();
            pause(120);
            check()?;
            let changed = safe() && pattern.live(6) == Some(1);
            // An active tab is also the focus destination of this test task.
            // Never call Invoke (which could activate a nested button).
            if changed && control.live(27) == Some(1) && control.live(26) == Some(0) {
                check()?;
                control.action();
                pause(70);
                check()?;
            }
            Ok(Outcome::attempted(ack, changed))
        }
    }
}
