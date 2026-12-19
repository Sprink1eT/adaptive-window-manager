//! M3a 共享样例对拍（#169）：与前端 m3a-auto-fit-contract.test.ts /
//! m3a-auto-fit-state-machine.test.ts 共读同一份 m3a-auto-fit-v1.json；
//! #214 另读增量样例 m3a-toast-hover-v1.json，并按其 `supersedes` 跳过按旧 60 秒规则写成的旧条目。
//! 本地镜像类型与消费端状态机只存在于测试，不注册命令、不改权限、不建窗口；
//! 真实运行时不在本模块声明范围。

use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::Value;

pub(super) mod hover;
pub(super) mod shape_tests;
pub(super) mod shapes;
pub(super) mod state_machine;

const M3A_FIXTURE: &str = include_str!("../../../../ui/src/ipc/fixtures/m3a-auto-fit-v1.json");

pub(super) fn fixture() -> Value {
    serde_json::from_str(M3A_FIXTURE).expect("M3a 共享样例应为合法 JSON")
}

const M3A_HOVER_FIXTURE: &str =
    include_str!("../../../../ui/src/ipc/fixtures/m3a-toast-hover-v1.json");

/// #214 增量样例（悬停暂停、逐卡关闭与租约）。
pub(super) fn hover_fixture() -> Value {
    serde_json::from_str(M3A_HOVER_FIXTURE).expect("M3a 悬停增量样例应为合法 JSON")
}

/// 旧样例里被 #214 作废的条目名（`supersedes.<section>`）：接线新规则后两端一致跳过。
pub(super) fn superseded(section: &str) -> Vec<String> {
    hover_fixture()["supersedes"][section]
        .as_array()
        .unwrap_or_else(|| panic!("supersedes.{section} 应为数组"))
        .iter()
        .map(|v| v.as_str().expect("应全为字符串").to_owned())
        .collect()
}

pub(super) fn roundtrip<T>(value: &Value)
where
    T: Serialize + DeserializeOwned + std::fmt::Debug,
{
    let typed: T = serde_json::from_value(value.clone()).expect("样例应能反序列化");
    let back = serde_json::to_value(&typed).expect("契约类型应能序列化");
    assert_eq!(&back, value, "往返后应与样例逐值一致");
}

pub(super) fn fixture_strings(doc: &Value, section: &str, key: &str) -> Vec<String> {
    doc[section][key]
        .as_array()
        .unwrap_or_else(|| panic!("{section}.{key} 应为数组"))
        .iter()
        .map(|v| {
            v.as_str()
                .unwrap_or_else(|| panic!("{key} 应全为字符串"))
                .to_owned()
        })
        .collect()
}
