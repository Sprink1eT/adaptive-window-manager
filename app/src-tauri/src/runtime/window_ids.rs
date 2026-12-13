//! 会话内不透明窗口标识分配器。
//!
//! 标识只用单调递增序号（`w_1`、`w_2`…）：与 HWND/PID 无任何数值关系，
//! 不可逆推导；窗口关闭后条目保留、序号永不复用，旧标识不会指到新窗口。

/// 按窗口身份分配不透明 ID。线性表足够：同时打开的窗口数量级很小。
pub struct WindowIdRegistry<K> {
    next: u64,
    ids: Vec<(K, String)>,
}

impl<K: Eq + Clone> WindowIdRegistry<K> {
    pub fn new() -> Self {
        Self {
            next: 0,
            ids: Vec::new(),
        }
    }

    /// 已分配则返回原 ID；未分配则递增分配新 ID（永不复用已发放序号）。
    pub fn id_for(&mut self, identity: &K) -> String {
        if let Some(existing) = self.lookup(identity) {
            return existing;
        }
        self.next += 1;
        let id = format!("w_{}", self.next);
        self.ids.push((identity.clone(), id.clone()));
        id
    }

    /// 只查不分配：失败项回读等路径需要原 ID，但不应凭空造新号。
    pub fn lookup(&self, identity: &K) -> Option<String> {
        self.ids
            .iter()
            .find(|(held, _)| held == identity)
            .map(|(_, id)| id.clone())
    }
}

impl<K: Eq + Clone> Default for WindowIdRegistry<K> {
    fn default() -> Self {
        Self::new()
    }
}
