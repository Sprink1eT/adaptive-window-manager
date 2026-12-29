# 开工与交付证据核对

总管用一份仓外清单找出需要跟进的项目。Issue 和 PR 仍是交接依据。参考 [super-board](https://github.com/EricTechPro/super-board) 的逐项验收、跨轮复核和提交核对，沿用本仓库的[工作流](workflow.md)与[真机底线](safety-guardrails.md)。无需安装插件或修改 GitHub 权限。

## 怎么试

1. 在 #305 自测，合入后按开工顺序试用三个新 L0/L1 单。总管开工前从 Issue 提取下表字段，核对在途名额、写入者、分支、前置任务与时间盒。每条完成检查独立编号，写清预期、操作和证据来源。运行 start，有缺口先补原单。
2. 执行者在 PR 按 A 编号写结果和脱敏证据。审查者独立核对代码与原始验收条件，每个问题给 R 编号、位置、影响和反例。总管据此追加记录并运行 audit。返修只派回原写入者，保持时间盒。交接时在 PR 写最新 SHA、已验、未验、未销项编号及下一步。
3. 总管在循环外运行 live。逐项比对原单、历次审查、实际测试结果和最新差异，确认无遗漏。按工作流核实其余 CI、草稿状态、合并冲突、独审、未解决线程和合并人。提交变化即作废旧结论，重新验证。即使全绿，仍须核对头提交并交用户逐单决定。
4. 三单后在现有每日状态汇总拦下的漏项、误报和重复录入负担。建议仅在无错误放行且有实际收益时扩大范围。若误报、工具不可用或产生重复维护，回到原单逐条人工复核，记录原因。缺证、超时、风险不明仍按工作流停。暂不增加看板服务、无人值守派工或自动返修。

## 清单示例

下例只展示 A1，实际须逐项抄全。将下例按实际 Issue 改写为仓外 UTF-8 JSON。仅 `kind` 为 `task`、`feature`、`decision` 或 `spike` 时最长两天，缺陷 `bug` 或未识别类型限一天。无依赖也写空数组。有依赖时每项填 `{"name":"前置编号与条件","passed":true,"proof":"可核查的通过记录"}`。例如 #277 依赖 #283，只有探针和分项证据时填 false，不能据此开工。

```json
{
  "issue": 305,
  "kind": "task",
  "owner": "Codex-305",
  "worktree": "305-evidence",
  "risk": "L1",
  "goal": "核对交付证据",
  "exclude": "真实窗口与自动合并",
  "start": "2026-12-21T23:59:00+08:00",
  "end": "2026-12-23T23:59:00+08:00",
  "requires": [],
  "criteria": [
    {
      "id": "A1",
      "expect": "开工缺项拦截",
      "method": "合成开工测试"
    }
  ],
  "history": []
}
```

从仓库根目录运行。用实际清单路径替换示例路径。只在已核对的工作树取 HEAD，远端比较使用审过的完整 40 位小写 SHA。

```powershell
$file = Join-Path $env:TEMP 'awm-305-candidate-evidence.json'
node scripts/evidence.mjs start $file
$reviewed = git rev-parse HEAD
node scripts/evidence.mjs audit $file $reviewed
# 仅在允许联网时，先在清单顶层补数字 pr
node scripts/evidence.mjs live $file $reviewed
```

在 history 数组按发生顺序追加下列对象，替换示例值。失败用 fail，未验用 pending。每次改头都要为所有条目追加新结论。问题未解决时沿用原编号追加 fail，不重复 open。回归证据写具体命令和结果，纯文档问题写复核方法与结果。

```json
[
  {"id":"A1","sha":"<核验提交>","status":"pass","proof":"<命令、结果、证据位置>","reviewer":"<非作者标识>"},
  {"id":"R1","status":"open","expect":"旧提交应报缺口","method":"更换头提交后检查退出码"},
  {"id":"R1","status":"pass","sha":"<核验提交>","proof":"<对应差异位置和复核结论>","fix":"<修复提交>","regression":"<回归结果>","reviewer":"<非作者标识>"}
]
```

## 结果边界

- start、audit 只读本地文件。live 另用已登录的 gh 读取本仓库单个 PR，核对编号、同仓来源、开放状态、目标 main、正文中的 Refs / Closes / Fixes #编号、头提交和两项必需检查，确认两项均来自 `Tauri Windows CI`，各有且仅有一条成功记录且无其他同名记录。只取当时快照，不轮询、不推送、不触发检查、不合并。纯离线 Loop 禁用 live。
- 退出 0 表示所查字段齐全，1 表示缺口，2 表示调用、文件或查询异常。终端表只列本地记录。清单不防删改，不会自动发现漏抄的审查、确认身份或验证证据真伪。跨机从 GitHub 重建时核对所有编号。勿录入隐私信息、窗口标题、截图或凭据。
- 工具回归用 `node --test scripts/evidence.test.mjs`。它只测合成数据，不覆盖产品构建或 Windows 验收。
