//! 成员注册表：夹具 run\members.json → 临时 ID（1 起的序号）与已验证身份。
//! 前端只见临时 ID、字母标签和图标；句柄与进程信息只留在这里。
use super::{icon, winid};
use crate::logic::identity::{self, Identity, Reject};
use crate::logic::stack::{Member, MemberId};
use serde::Deserialize;
use std::path::Path;

#[derive(Deserialize)]
struct RawMember {
    id: String,
    pid: u32,
    hwnd: isize,
    #[serde(default)]
    protected: bool,
}

pub struct Record {
    pub id: MemberId,
    pub label: String,
    pub identity: Identity,
    pub protected: bool,
    /// 窗口图标的 PNG（base64），取不到则为空，界面用字母徽标代替
    pub icon_png_b64: Option<String>,
}

#[derive(Default)]
pub struct Registry {
    records: Vec<Record>,
}

impl Registry {
    /// 从 members.json 建表。pid 与窗口实际所属进程不符的成员拒绝入组并写日志。
    pub fn load(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("读取 {} 失败：{e}", path.display()))?;
        let raw: Vec<RawMember> = serde_json::from_str(&text).map_err(|e| format!("members.json 格式错误：{e}"))?;
        let mut records = Vec::new();
        for (i, m) in raw.into_iter().enumerate() {
            let id = (i + 1) as MemberId;
            let Some(identity) = winid::identity_of(m.hwnd).filter(|x| x.pid == m.pid) else {
                crate::config::log(&format!("成员#{id} 登记 结果=拒绝 原因=窗口不存在或进程与记录不符"));
                continue;
            };
            // 受保护以实际窗口为准（类名 / 窗口属性），不只信 JSON
            let protected = m.protected || winid::is_protected(m.hwnd);
            let icon_png_b64 = if protected { None } else { icon::window_icon_png_b64(m.hwnd) };
            records.push(Record { id, label: m.id, identity, protected, icon_png_b64 });
        }
        Ok(Self { records })
    }

    pub fn members(&self) -> Vec<Member> {
        self.records
            .iter()
            .map(|r| Member { id: r.id, label: r.label.clone(), protected: r.protected })
            .collect()
    }

    pub fn ids(&self) -> Vec<MemberId> {
        self.records.iter().map(|r| r.id).collect()
    }

    pub fn get(&self, id: MemberId) -> Option<&Record> {
        self.records.iter().find(|r| r.id == id)
    }

    /// 执行任何系统操作前再核一次身份：关闭或句柄被复用则拒绝。
    pub fn verify(&self, id: MemberId) -> Result<&Record, Reject> {
        let rec = self.get(id).ok_or(Reject::Gone)?;
        identity::verify(&rec.identity, winid::identity_of(rec.identity.hwnd).as_ref())?;
        Ok(rec)
    }

    /// 已不存在的成员 ID（轮询用，发现窗口被关闭）。
    pub fn dead_members(&self, alive_of: &[MemberId]) -> Vec<MemberId> {
        alive_of
            .iter()
            .copied()
            .filter(|id| self.verify(*id).is_err())
            .collect()
    }
}
