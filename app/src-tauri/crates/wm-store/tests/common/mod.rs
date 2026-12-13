//! 集成测试共用脚手架：在系统临时目录动态建旧库/新库，测后清理（不入仓任何 `.db`）。
#![allow(dead_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use rusqlite::{params, Connection};
use serde_json::Value;

/// 临时目录：唯一命名避免与其他测试/进程相撞，`Drop` 时回收。
pub struct TempDir {
    path: PathBuf,
}

impl TempDir {
    pub fn new(name: &str) -> Self {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("wm-store-test-{}-{name}-{seq}", std::process::id()));
        fs::create_dir_all(&path).expect("创建测试临时目录");
        Self { path }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

/// 读共享对拍样例（Python 侧导出、Rust 侧消费的同一份 JSON）。
pub fn load_legacy_fixture() -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/legacy_import.json");
    let text = fs::read_to_string(&path).expect("读取 legacy_import.json 样例");
    serde_json::from_str(&text).expect("legacy_import.json 必须是合法 JSON")
}

/// 目录顶层条目名集合（导入前后对比，用来证明没多出 `-wal`/`-shm`）。
pub fn dir_entries(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .expect("读取测试目录")
        .map(|e| {
            e.expect("目录条目")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    names.sort();
    names
}

/// 把样例 JSON 值转成 rusqlite 值（动态建旧测试库时逐列写入用）。
fn json_to_sql(value: &Value) -> rusqlite::types::Value {
    match value {
        Value::Null => rusqlite::types::Value::Null,
        Value::Bool(b) => rusqlite::types::Value::Integer(i64::from(*b)),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                rusqlite::types::Value::Integer(i)
            } else {
                rusqlite::types::Value::Real(n.as_f64().unwrap_or(0.0))
            }
        }
        Value::String(s) => rusqlite::types::Value::Text(s.clone()),
        Value::Array(_) | Value::Object(_) => rusqlite::types::Value::Text(value.to_string()),
    }
}

/// 在临时位置动态生成旧版 `profiles.db`（表结构与旧 `store.py` 一字对齐）。
pub fn create_legacy_profiles_db(
    path: &Path,
    profiles: &[Value],
    envelopes: &[Value],
) -> Result<(), rusqlite::Error> {
    let conn = Connection::open(path)?;
    conn.execute_batch(
        "CREATE TABLE profiles (\
            process_name TEXT NOT NULL, class_name TEXT NOT NULL, \
            title_rule TEXT NOT NULL DEFAULT '', res_w INTEGER NOT NULL, \
            res_h INTEGER NOT NULL, dpi INTEGER NOT NULL, source TEXT NOT NULL, \
            width INTEGER NOT NULL, height INTEGER NOT NULL, anchor TEXT NOT NULL, \
            score REAL, updated_at REAL NOT NULL, \
            PRIMARY KEY (process_name, class_name, title_rule, res_w, res_h, dpi, source)\
        ) WITHOUT ROWID; \
        CREATE TABLE envelopes (\
            app_id TEXT PRIMARY KEY, tiers_json TEXT NOT NULL, \
            height_rule TEXT NOT NULL, source TEXT NOT NULL, \
            min_width INTEGER NOT NULL, min_height INTEGER NOT NULL, \
            saturation_width INTEGER, aspect_ratio REAL, dpi INTEGER NOT NULL, \
            updated_at REAL NOT NULL\
        );",
    )?;
    for row in profiles {
        conn.execute(
            "INSERT INTO profiles (process_name, class_name, title_rule, res_w, res_h, dpi, \
                    source, width, height, anchor, score, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                json_to_sql(&row["process_name"]),
                json_to_sql(&row["class_name"]),
                json_to_sql(&row["title_rule"]),
                json_to_sql(&row["res_w"]),
                json_to_sql(&row["res_h"]),
                json_to_sql(&row["dpi"]),
                json_to_sql(&row["source"]),
                json_to_sql(&row["width"]),
                json_to_sql(&row["height"]),
                json_to_sql(&row["anchor"]),
                json_to_sql(&row["score"]),
                json_to_sql(&row["updated_at"])
            ],
        )?;
    }
    for row in envelopes {
        conn.execute(
            "INSERT INTO envelopes (app_id, tiers_json, height_rule, source, min_width, \
                    min_height, saturation_width, aspect_ratio, dpi, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                json_to_sql(&row["app_id"]),
                json_to_sql(&row["tiers_json"]),
                json_to_sql(&row["height_rule"]),
                json_to_sql(&row["source"]),
                json_to_sql(&row["min_width"]),
                json_to_sql(&row["min_height"]),
                json_to_sql(&row["saturation_width"]),
                json_to_sql(&row["aspect_ratio"]),
                json_to_sql(&row["dpi"]),
                json_to_sql(&row["updated_at"])
            ],
        )?;
    }
    Ok(())
}
