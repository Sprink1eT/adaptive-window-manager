"""手动 Beta 的只读门禁。两次调用各自读取 GitHub，不复用上次结论。"""

import json
import os
import re
import subprocess
import sys
from dataclasses import dataclass
from datetime import datetime
from typing import Any

OWNER = "Sprink1eT"
REPO = f"{OWNER}/adaptive-window-manager"
REQUIRED = {
    "ci.yml": ("test",),
    "tauri-ci.yml": ("Windows npm and Cargo checks", "Windows NSIS package check"),
}
Record = dict[str, Any]


@dataclass(frozen=True)
class GateDecision:
    ok: bool
    reasons: tuple[str, ...]


def context_errors(context: Record) -> list[str]:
    expected = {
        "event": "workflow_dispatch",
        "repository": REPO,
        "owner": OWNER,
        "actor": OWNER,
        "triggering_actor": OWNER,
        "ref": "refs/heads/main",
    }
    errors = [
        f"{key} 不符合授权条件" for key, value in expected.items() if context.get(key) != value
    ]
    sha = context.get("candidate_sha")
    if not isinstance(sha, str) or not re.fullmatch("[0-9a-f]{40}", sha):
        errors.append("候选 SHA 格式错误")
    elif sha != context.get("sha"):
        errors.append("候选与触发提交不同")
    return errors


def latest(runs: list[Record]) -> Record:
    # 时间相同时不能靠 API 顺序猜测哪次覆盖哪次。
    times = [datetime.strptime(run["created_at"], "%Y-%m-%dT%H:%M:%SZ") for run in runs]
    newest = max(times)
    if times.count(newest) != 1:
        raise ValueError("最新运行不唯一")
    return runs[times.index(newest)]


def successful(item: Record) -> bool:
    return item.get("status") == "completed" and item.get("conclusion") == "success"


def workflow_errors(name: str, sha: str, runs: list[Record]) -> list[str]:
    run = latest(runs)
    expected = {
        "event": "push",
        "head_branch": "main",
        "head_sha": sha,
        "path": f".github/workflows/{name}",
    }
    if (
        any(run.get(key) != value for key, value in expected.items())
        or run["repository"]["full_name"] != REPO
        or run["head_repository"]["full_name"] != REPO
        or not successful(run)
    ):
        return [f"{name} 最新运行来源不可信或未成功"]
    errors = []
    for job_name in REQUIRED[name]:
        matches = [job for job in run["jobs"] if job["name"] == job_name]
        if len(matches) != 1:
            errors.append(f"{job_name} 缺失或重复")
            continue
        job = matches[0]
        if (
            not successful(job)
            or job["head_sha"] != sha
            or job["run_id"] != run["id"]
            or job["run_attempt"] != run["run_attempt"]
        ):
            errors.append(f"{job_name} 未成功或不属于当前运行")
    return errors


def evaluate_gate(context: Record, facts: Record) -> GateDecision:
    errors = context_errors(context)
    if not errors:
        try:
            repo = facts["repository"]
            if (
                repo["full_name"] != REPO
                or repo["owner"]["login"] != OWNER
                or repo["owner"]["type"] != "User"
                or repo["fork"] is not False
            ):
                errors.append("仓库或所有者不可信")
            if facts["comparison"] not in ("ahead", "identical"):
                errors.append("不能确认 main 包含候选")
            for name in REQUIRED:
                errors.extend(workflow_errors(name, context["sha"], facts[name]))
        except (KeyError, TypeError, ValueError, AttributeError):
            errors.append("检查证据缺失、格式错误或无法确定最新运行")
    return GateDecision(not errors, tuple(errors))


def api(path: str) -> Record:
    result = subprocess.run(
        ["gh", "api", f"repos/{REPO}{path}"],
        check=True,
        capture_output=True,
        timeout=30,
    )
    data = json.loads(result.stdout)
    if not isinstance(data, dict):
        raise ValueError("响应格式错误")
    return data


def complete_list(path: str, key: str) -> list[Record]:
    # 不能让分页截断隐藏更新的运行或重复作业。超过一页时保守拒绝。
    data = api(path)
    items = data[key]
    if not isinstance(items, list) or len(items) != data["total_count"]:
        raise ValueError("列表不完整")
    return items


def positive_id(value: Any) -> int:
    if type(value) is not int or value < 1:
        raise ValueError("运行标识无效")
    return value


def collect_facts(sha: str) -> Record:
    facts: Record = {"repository": api("")}
    for name in REQUIRED:
        path = f"/actions/workflows/{name}/runs?branch=main&event=push&head_sha={sha}&per_page=100"
        runs = complete_list(path, "workflow_runs")
        run = latest(runs)
        run_id = positive_id(run["id"])
        attempt = positive_id(run["run_attempt"])
        # 指定尝试号，避免重跑时把上一轮的成功作业拼进本轮。
        jobs = f"/actions/runs/{run_id}/attempts/{attempt}/jobs?per_page=100"
        run["jobs"] = complete_list(jobs, "jobs")
        facts[name] = runs
    # 以候选为基准，main 在其前方或与其相同才可放行。
    facts["comparison"] = api(f"/compare/{sha}...main")["status"]
    return facts


def main() -> int:
    context = {
        "event": os.getenv("GITHUB_EVENT_NAME"),
        "repository": os.getenv("GITHUB_REPOSITORY"),
        "owner": os.getenv("GITHUB_REPOSITORY_OWNER"),
        "actor": os.getenv("GITHUB_ACTOR"),
        "triggering_actor": os.getenv("GITHUB_TRIGGERING_ACTOR"),
        "ref": os.getenv("GITHUB_REF"),
        "sha": os.environ.get("GITHUB_SHA", ""),
        "candidate_sha": os.getenv("CANDIDATE_SHA"),
    }
    sha = os.environ.get("GITHUB_SHA", "")
    try:
        facts = {} if context_errors(context) else collect_facts(sha)
        decision = evaluate_gate(context, facts)
        if not decision.ok:
            for reason in decision.reasons:
                print(reason, file=sys.stderr)
            return 1
        with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as output:
            output.write(f"sha={sha}\nshort_sha={sha[:12]}\n")
    except (OSError, subprocess.SubprocessError, KeyError, TypeError, ValueError, AttributeError):
        print("无法取得完整的 GitHub 证据或写出门禁结果，拒绝发布", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
