import { execFileSync } from "node:child_process";
import { pathToFileURL } from "node:url";
import { setTimeout as sleep } from "node:timers/promises";

const required = ["Windows npm and Cargo checks", "Windows NSIS package check"];
const query = 'query($number:Int!){repository(owner:"Sprink1eT",name:"adaptive-window-manager"){pullRequest(number:$number){state baseRefName isCrossRepository isDraft headRefOid autoMergeRequest{enabledAt} mergeQueueEntry{id} mergeable mergeStateStatus reviewDecision reviewThreads(first:100){pageInfo{hasNextPage} nodes{isResolved}} commits(last:1){nodes{commit{oid statusCheckRollup{contexts(first:100){pageInfo{hasNextPage} nodes{...on CheckRun{name status conclusion workflowRunName:checkSuite{workflowRun{workflow{name}}}}}}}}}}}}}';

function snapshot(number) {
  const raw = execFileSync("gh", ["api", "graphql", "-f", "query=" + query, "-F", "number=" + number],
    { encoding: "utf8", timeout: 30000, stdio: ["ignore","pipe","ignore"] });
  const response = JSON.parse(raw);
  if (response.errors?.length) throw Error("GitHub");
  return response.data.repository.pullRequest;
}

function complete(connection) {
  return connection?.pageInfo?.hasNextPage === false && Array.isArray(connection.nodes);
}

export function classify(pr, sha) {
  const stop = reason => ({ state: "stop", reason });
  const wait = reason => ({ state: "wait", reason });
  if (pr?.state !== "OPEN") return stop("非开放 PR");
  // 先提示已安排的自动操作，避免被其他阻断原因掩盖。
  if (pr.autoMergeRequest !== null || pr.mergeQueueEntry !== null)
    return stop("自动合并或合并队列非空或未知，交用户核对");
  if (pr.baseRefName !== "main") return stop("目标不是 main");
  if (pr.isCrossRepository !== false) return stop("须确认同仓来源");
  if (typeof sha !== "string" || !/^[a-f0-9]{40}$/.test(sha) || pr.headRefOid !== sha) return stop("提交已变，重核证据");
  if (pr.mergeable === "CONFLICTING" || pr.mergeStateStatus === "DIRTY") return stop("冲突，交原写入者");
  if (pr.mergeStateStatus === "BEHIND") return stop("基线落后，核对影响");
  if (!complete(pr.reviewThreads)) return stop("审查线程不完整");
  if (pr.reviewThreads.nodes.some(t => t?.isResolved !== true) || pr.reviewDecision === "CHANGES_REQUESTED")
    return stop("有未决审查");
  const commit = pr.commits?.nodes?.[0]?.commit;
  const checks = commit?.statusCheckRollup?.contexts;
  if (commit?.oid !== sha || !complete(checks)) return stop("缺少完整的当前提交检查");
  const pending = [];
  for (const name of required) {
    const matches = checks.nodes.filter(c => c?.name === name);
    if (matches.length !== 1 || matches[0].workflowRunName?.workflowRun?.workflow?.name !== "Tauri Windows CI")
      return stop(name + " 缺失、重复或来源不符");
    const c = matches[0];
    if (["QUEUED","IN_PROGRESS","PENDING","WAITING","REQUESTED"].includes(c.status)) pending.push(name);
    else if (c.status !== "COMPLETED" || c.conclusion !== "SUCCESS") return stop(name + " 未成功 " + c.conclusion);
  }
  if (pr.mergeable !== "MERGEABLE" || ![null,"APPROVED"].includes(pr.reviewDecision)
    || !["CLEAN","BLOCKED","UNSTABLE","DRAFT"].includes(pr.mergeStateStatus)) return stop("合并状态待核");
  if (pending.length) return wait(pending.join(", "));
  if (pr.isDraft !== false) return stop("草稿，等待交接");
  if (pr.mergeStateStatus !== "CLEAN") return stop("合并状态待核");
  return { state: "handoff", reason: "转人工核验，未授权合并" };
}

export async function follow(read, sha, rounds, until, report, clock = Date.now, delay = sleep) {
  for (let i = 0; i < rounds; i++) {
    if (clock() + 30000 >= until) return 1;
    const result = classify(read(), sha);
    if (clock() >= until) return 1;
    report(result);
    if (result.state !== "wait") return result.state === "handoff" ? 0 : 1;
    if (i + 1 < rounds && clock() + 90000 < until) await delay(60000);
    else break;
  }
  return 1;
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const [number, sha, rounds = "1", end, ...rest] = process.argv.slice(2);
  const until = end === undefined ? Infinity : Date.parse(end);
  const calendar = new Date(end?.slice(0, 19) + "Z");
  if (!/^[1-9]\d{0,8}$/.test(number) || !/^[a-f0-9]{40}$/.test(sha)
    || !/^([1-9]|[12]\d|30)$/.test(rounds) || rest.length || (+rounds > 1 && !end)
    || (end !== undefined && (!Number.isFinite(until) || !Number.isFinite(+calendar)
      || !calendar.toISOString().startsWith(end.slice(0,19)) || !/^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(Z|[+-]\d\d:\d\d)$/.test(end)))) {
    console.error("用法 pr-follow.mjs PR号 完整SHA [1至30次 带时区截止时间]");
    process.exitCode = 2;
  } else {
    try {
      process.exitCode = await follow(() => snapshot(number), sha, +rounds, until,
        result => console.log("#" + number, sha, result.state, result.reason));
      if (process.exitCode) console.error("停止跟踪，检查阻塞、次数或截止时间");
    } catch {
      console.error("GitHub 查询异常，停止跟踪");
      process.exitCode = 2;
    }
  }
}
