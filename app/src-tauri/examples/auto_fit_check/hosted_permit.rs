//! 托管验收的纯许可状态机。调用方提供目标身份、输入和期限的核验结果。

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Operation {
    Fit,
    Undo,
}

#[derive(Default)]
enum Progress {
    #[default]
    Fit,
    Undo,
    Complete,
    Rejected,
}

pub(super) struct Permit<W> {
    window: Option<W>,
    progress: Progress,
    approved: bool,
}

impl<W> Default for Permit<W> {
    fn default() -> Self {
        Self {
            window: None,
            progress: Progress::Fit,
            approved: false,
        }
    }
}

impl<W: Copy + Eq> Permit<W> {
    pub(super) fn observe(&mut self, window: W, correct_identity: bool) -> bool {
        if !correct_identity || self.window.is_some() || !self.healthy() {
            return self.reject();
        }
        self.window = Some(window);
        true
    }

    pub(super) fn approve(&mut self, window: W, operation: Operation) -> bool {
        if self.window != Some(window) || !self.awaiting(operation) {
            return self.reject();
        }
        self.approved = true;
        true
    }

    pub(super) fn awaiting(&self, operation: Operation) -> bool {
        self.window.is_some() && !self.approved && self.expects(operation)
    }

    pub(super) fn destroy(&mut self, window: W) {
        if self.window == Some(window) {
            self.reject();
        }
    }

    pub(super) fn healthy(&self) -> bool {
        !matches!(self.progress, Progress::Rejected)
    }

    pub(super) fn reject(&mut self) -> bool {
        self.progress = Progress::Rejected;
        self.approved = false;
        false
    }

    /// 在同一个许可锁内核验并消费。旧请求或第二次请求会封闭本轮。
    pub(super) fn consume(
        &mut self,
        operation: Operation,
        still_owned: bool,
        input_unchanged: bool,
        unexpired: bool,
    ) -> bool {
        if !self.approved
            || !self.expects(operation)
            || !still_owned
            || !input_unchanged
            || !unexpired
        {
            return self.reject();
        }
        self.approved = false;
        self.progress = match operation {
            Operation::Fit => Progress::Undo,
            Operation::Undo => Progress::Complete,
        };
        true
    }

    fn expects(&self, operation: Operation) -> bool {
        matches!(
            (&self.progress, operation),
            (Progress::Fit, Operation::Fit) | (Progress::Undo, Operation::Undo)
        )
    }
}
