# 任务 02：`wm.store` 配置缓存

- **分支：** `feat/02-store`
- **依赖：** 00　**可并行：** 01、03

## 目标

用 SQLite 持久化 Profile，支持“手动偏好优先于自动结果”和 JSON 导入导出。

## 要点

- 数据库默认路径 `%LOCALAPPDATA%\AdaptiveWM\profiles.db`，构造函数接受任意路径（测试用临时目录）。
- 表结构：主键为 `(process_name, class_name, title_rule, res_w, res_h, dpi, source)`，同一个 key 可以同时存一条 AUTO 和一条 MANUAL。
- `get()` 有 MANUAL 返回 MANUAL，否则返回 AUTO，都没有返回 `None`。
- `make_key(win)`：默认 `title_rule=None`；若进程是 `msedge.exe` / `chrome.exe`，预留按域名区分的钩子（本任务先返回 `None`，写 TODO）。
- 带 `schema_version` 表，为以后升级留口。
- 读操作要快：`get()` 在 1,000 条数据下 < 2 ms。

## 单元测试（必须）

- [ ] put / get / delete 往返
- [ ] MANUAL 覆盖 AUTO 的优先级
- [ ] 不同分辨率 / DPI 的 key 互不干扰
- [ ] export → 新库 import，数据一致
- [ ] 1,000 条数据下 `get()` 性能

## 验收标准

- [ ] `uv run pytest tests/test_store.py` 全绿，覆盖率 ≥ 90%
