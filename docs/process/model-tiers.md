# 模型分档表

模型档与 PR 风险档独立。主管在对应档内选择，派工和交付记录实际模型；升档记录原因。审查由非作者承担。每档恰有两个并列首选和一个备用，在同档内按任务选择一位。前端优先 Claude，后端优先 GPT 和 Gemini。端别偏好限对应档内，不因偏好跨档或改变首备关系。

| 档位 | 场景 | 首选 | 备用 |
| --- | --- | --- | --- |
| 常规 | 清点、夹具、小改动和常规实施 | OpenCode Muse Ember 1.1 Max（仅核实免费可用时）、Codex GPT-6.1 Terra High | Gemini 4 Hydrogen Medium |
| 审查 | 非作者独立审查 | Codex GPT-6.2 Sol Medium、Claude Sonnet 5.5 High | Gemini 4 Neon Medium |
| 专项 | 权限、并发、窗口安全和跨端争议 | Codex GPT-6.3 Astra Medium、Claude Opus 5.5 Medium | Gemini 4 Neon High |

本地前端主管由 Orca 的 Claude Sonnet 5.5 High 担任，主管角色与任务模型档分开，不新增任务档。GPT-6.2 Sol 的禁令已解除，包括 High。任务仍按上表对应档选择，审查首选保持 Medium，不因解禁默认升档。

首版随 #192 由用户确认。新模型、额度耗尽或免费期结束需改表时，总管提出方案及理由，经用户同意后以 L1 小 PR 仅更换本表中的型号，无需新 ADR。不得假定免费或静默切换收费通道。
