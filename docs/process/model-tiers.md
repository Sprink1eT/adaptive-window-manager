总管只做判断与派工，不亲自实施。

# 模型选择

按任务难度、订阅余量和可核实成本，选择能胜任的低成本模型。风险档决定检查与合并要求，模型档只帮助选人；遵守[工作流](workflow.md)的单写入者、时间盒和独审规则。

- 常规：先考虑脚本，再考虑已核实的免费入口，按需使用订阅。边界清楚的文档、夹具和实现优先低成本模型。
- 审查：选择非作者模型。普通 L1 按工作流独审；L2 独审并由用户合并。高风险可跨模型家族，追加审查聚焦争议、证据缺口或返修差异。
- 专项：权限、并发、窗口安全或跨端争议按具体能力缺口升档，说明理由；条件允许时先提供最小反例。升降档均记录原因，先排查环境、权限和证据问题。

派工明确模型、思考强度和速度，核对实际回执；入口不支持或未回显的参数记未知，不伪报。免费失效不自动转付费；按量调用先明确预算、重试上限、验收和停止条件。无获准入口就上报。

按改动选择检查；离线检查不得触发真实窗口或 UIA，真机操作另按工作流授权和验收。禁止将用户隐私数据发往外部服务，受保护窗口不截图或上云。

沿用 Issue、PR 和现有状态记录渠道，记录实际模型、通道、结果、返工、耗时与用量或未知，区分免费、订阅和按量。每累计十个可比任务，复盘首次通过、返工、耗时和用量，再调整分档。

## 附录：入口快照（核验日期：2026-12-17）

此快照来自当日记录，不代表当前可用或获准；可选、可用、实际回执和计费分别核验，未核验不默认放行。

- Codex 可选 `gpt-6.1-terra`、`gpt-6.2-sol`、`gpt-6.3-astra`；Claude Code 可选 `claude-sonnet-5-5`、`claude-opus-5-5`、`claude-haiku-5-5`；Antigravity 可选 `gemini-4-hydrogen`、`gemini-4-neon`。目录不证明余量或实际调用。
- 简单任务可先用 Terra Low / Medium，普通组件或跨文件修改可用 Sonnet Medium / Sol Medium；复杂争议可用 Sol High / Astra High，难以定稿的交互或跨文档矛盾可用 Opus Medium。Neon High 的视觉审阅仅限合规合成画面。
- OpenCode 2.5.1 的 `opencode/deepseek-v4.1-flash-free` 标注免费；原生探针返回 cost=0，但未回显强度，不能代表整单账单。Orca 不支持此入口单独传 effort。见 [OpenCode 变体](https://opencode.ai/docs/models)。
- Qoder CN 1.1.107 列出 `DeepSeek-V4.1-Flash-1214`、`Qwen4-Max` 和 `Qwen-4.0-Max`；显示名不能证明 Custom ID 或结算账户。原生 CLI 提供模型和思考参数，Orca 的 qoder-cn 启动不接受 model；计费接口未核验。参阅 [Custom 向导](https://docs.qoder.com/cli/custom-models)和 [CLI 选项](https://docs.qoder.com/cli/cli-reference)，未验证组合不上自动派工。
- 不选 Argon；Carbon 仅经用户另批使用。禁用 Sonnet Max，其他模型默认不用 Max、Ultra、Persistent 或额外加速。Claude 同样失败先查原因，自动重试最多三轮，更严格的停止条件优先。
