//! 窗口身份校验：临时 ID 注册时记下 (句柄, 进程 ID, 进程创建时间)，执行前再比一次。
//! 句柄会被系统复用，只比句柄不够：同句柄换了进程必须拒绝。

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Identity {
    pub hwnd: isize,
    pub pid: u32,
    /// 进程创建时间（FILETIME 的 u64），同一 pid 被复用时也能区分
    pub created: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reject {
    /// 窗口已不存在
    Gone,
    /// 句柄还在，但属于另一个进程（句柄复用）
    ProcessChanged,
}

impl Reject {
    pub fn reason(self) -> &'static str {
        match self {
            Reject::Gone => "窗口已关闭",
            Reject::ProcessChanged => "句柄已被其他进程复用",
        }
    }
}

/// `live` 是此刻按同一句柄查到的身份（窗口不存在则为 None）。
pub fn verify(registered: &Identity, live: Option<&Identity>) -> Result<(), Reject> {
    let live = live.ok_or(Reject::Gone)?;
    if live.pid != registered.pid || live.created != registered.created {
        return Err(Reject::ProcessChanged);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const REG: Identity = Identity { hwnd: 100, pid: 7, created: 55 };

    #[test]
    fn same_process_passes() {
        assert_eq!(verify(&REG, Some(&REG)), Ok(()));
    }

    #[test]
    fn closed_window_rejected() {
        assert_eq!(verify(&REG, None), Err(Reject::Gone));
    }

    #[test]
    fn same_handle_new_process_rejected() {
        let other = Identity { pid: 9, ..REG };
        assert_eq!(verify(&REG, Some(&other)), Err(Reject::ProcessChanged));
        // pid 被复用但创建时间不同，同样拒绝
        let reused_pid = Identity { created: 99, ..REG };
        assert_eq!(verify(&REG, Some(&reused_pid)), Err(Reject::ProcessChanged));
    }
}
