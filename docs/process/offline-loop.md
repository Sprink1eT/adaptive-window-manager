# 离线 Loop 逐轮核对

按[工作流](workflow.md#纯离线低风险-loop)执行。参考 [pstack 的批次巡检](https://github.com/cursor/plugins/blob/main/pstack/skills/poteto-mode/playbooks/autopilot-full.md)，仅为已授权的离线任务提示下一项。没有定时服务、自动派工、命令执行、联网或合并能力。它不能授予权限、验证证据真假、检测用户返回或中断进程。

## 总管怎么用

1. 先核本轮用户范围、安全边界、全局并行余量和每个 Issue 原时间盒。把清单保存在仓外本地普通文件中。下例中的时间、标识和任务都是假数据。按依赖顺序填一到三项，after 引用前面的 Issue。用实际规范化工作树路径、人员标识和模型名。minutes 填单次开发、返修或独审所需时间的保守上界。L1 开工和返修都为下一次独审留出一次调用及相应时间，优先处理待审项。deadline 不得延长原截止时间。
2. 每轮先查用户新指令、时间、在途任务、工作树、提交和产物，禁止仅凭 Agent 回报认定有进展。用户返回、撤销、全局异常或失去监控时，立即停派并通知在途者安全停止，把 signal 改为 returned、cancel 或 unsafe。不要等下轮。系统无法持续监控时不启动无人值守。
3. 总管独占清单写入，在仓库根运行 `node scripts/offline-loop.mjs <清单路径>`。仅 candidate 可以进入人工范围复核。确认下一步无需联网、安装、外部写入、个人数据、真实窗口或 UIA，且不涉及禁改项。先登记 running 并扣一次，再派给指定执行者。试点只建议串行，已有并行也须逐条登记。remaining 是派出前余量。
4. 一次调用占 history 一行，结束后原位改该行 result 并填 proof，保留已结束的行。pass 需可复核证据，L1 开发通过后进入 review，独审退回用 fail。可修复的同项失败累计两次挂起。风险不明、缺证、需裁决或实测用 hold。held 内任务及其依赖停止，独立项可继续。失联先确认旧执行者已停止，无法确认就停批，禁止直接替换。
5. 退出 0 读 action，complete 收尾。退出 1 停派，若仅提示等待回报且各项时间仍足则等回报再查，原截止时间到达或无效须立即通知安全停止，其他情况收尾。退出 2 或意外错误也停。核验清理结果，交接各项最后提交、差异、已验、未验、阻塞和剩余次数。到期、撤销或异常后不得自行恢复。任何 GitHub 操作在循环外按原流程处理。

```json
{
  "signal":"continue", "limit":4, "reserveMinutes":10,
  "start":"2026-01-01T10:00:00Z", "end":"2026-01-01T11:00:00Z",
  "tasks":[
    {"issue":1,"tree":"a","risk":"L1","scope":"合成测试","offline":true,
     "owner":"dev","model":"m","reviewer":"peer","reviewModel":"r","minutes":5,
     "after":[],"deadline":"2026-01-01T11:00:00Z"}
  ],
  "history":[
    {"issue":1,"actor":"dev","model":"m","phase":"work","result":"pass","proof":"提交与单测结果位置"},
    {"issue":1,"actor":"peer","model":"r","phase":"review","result":"running"}
  ]
}
```

新批次 history 用空数组。合成演练运行 `node --test scripts/offline-loop.test.mjs`，覆盖预算、并行、退回、复审、提前停止和依赖挂起，不启动真实批次。

## Codex 原生执行入口

用户明确要求运行离线任务时，总管可使用 [awm-offline-loop](../../.agents/skills/awm-offline-loop/SKILL.md) 完成派发、巡检、返修和收尾。没有自动发现技能的会话按链接读取。适合把同一阶段留在一个会话里，跨会话只交接已封存记录，禁止接管在途写入者。并行会话共享三个名额，启动前核对实际占用。不得重用其他会话的工作树、批次目录或 Issue。

### 启动和交接

- 上面的 JSON 是格式示例。新建仓外专用目录，在 plan.json 顶层另填 otherActive（已核对的其他会话在途 Issue 数组，无则 []）和 occupancyProof（核对时间、会话和交接依据），再填实际授权时间、空 history 和本地绝对 tree。每个任务另填 head（完整 Git 提交）、验收方法与模型强度。目录和计划由总管独占，结果只进入该目录，任务仓库保持干净。占用信息是总管核实的快照，不是跨进程锁。首版用于只读验证和合成产物，不直接改代码。待采纳的修改在循环外按正常流程处理。
- 根目录运行 `node scripts/native-loop.mjs 操作 批次绝对路径`。init 先核对初始清单和工作树，验证失败不创建 journal，修正后可重试。通过后独占创建 journal，先记账再输出 dispatch。总管将原生任务 ID 和 ticket 留在仓外，按技能调用子 Agent；脚本不调用外部模型或 shell 命令清单。pulse 做一次本地检查，返回 wait 时继续等。每次调用最长 minutes 分钟，超过 90 秒未巡检则下次调用停止。只有当前活跃会话执行巡检和中断，不存在常驻守护进程。会话断开时脚本不能杀掉子任务，恢复时先确认停机，禁止自动续跑。
- 每次核验后覆盖 result.json，例 `{"ticket":"当前票号","actor":"dev","model":"m","result":"fail","proof":"本批样本第 2 行缺失，对照测试失败"}`，再调用 result。返回 dispatch 时已登记下一次调用，禁止重放。任务 ID、模型和证据真实性由总管核对，文件不防恶意篡改。
- 收到停止指令立刻中断在途者。stop 或批次目录出现 STOP 文件时，脚本在本次或下次检查封存。退出 0 查 action，complete 表示清单结束。1 表示停批，2 表示异常。终态读取 handoff.json 并补充实际停机、产物和未验情况。若工作区或记录异常无法封存，保留目录人工核对。journal 中每个序号的 busy 是独占占位，有同号 json 表示该步已提交，孤立占位禁止抢锁。
- 运行 `node --test scripts/native-loop.test.mjs scripts/offline-loop.test.mjs` 可用本地临时仓库和合成数据检查协议。

### 云端合成脚本测试

当系统临时目录的祖先链中有 `.git`（例如云实例有 `/tmp/.git`），用 `AWM_TEST_TMPDIR` 指定合成测试的临时根目录。请选择现有可写的绝对路径，解析符号链接后从该路径到文件系统根目录都不能有 `.git`。测试会为每个用例创建并清理独立子目录。

例如，确认当前 Linux 实例的 `/dev/shm` 符合这些条件后，从仓库根目录运行全部 Node 脚本测试。

```bash
AWM_TEST_TMPDIR=/dev/shm node --test scripts/*.test.mjs
```

`AWM_TEST_TMPDIR` 只由 `native-loop.test.mjs` 的合成夹具读取。正式批次记录目录仍须遵守仓外记录约束。
