# 适窗 · Adaptive Window Manager

适窗是一款面向 Windows 的内容感知自适应窗口管理工具，采用 **Tauri 2 + Rust + React/TypeScript** 构建，工程代码全部位于 [`app/`](app/README.md)。

> 旧版 Python v0.3 公开版仍可在 [Releases](https://github.com/Sprink1eT/adaptive-window-manager/releases/tag/v0.3.0) 下载，完整历史代码已保存在 Git 标签 `archive/pre-reset-2026-12-23` 中。

## 快速开始（本地开发与体验）

- **协作与自动交付规则**：见 [AGENTS.md](AGENTS.md)（Codex 会自动读取）。
- **产品规划与视觉规范**：见 [docs/current/plan-v0.4-tauri.md](docs/current/plan-v0.4-tauri.md) 与 [docs/current/design-system.md](docs/current/design-system.md)。

在 `app/` 目录下运行：

```powershell
# 启动开发体验版
npm run tauri dev

# 本地门禁检查（前端 + 后端）
node ../scripts/check_repo_invariants.mjs
npm run lint
npm test
npm run build
cd src-tauri
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```
