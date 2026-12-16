"""只用合成响应，不读取真实令牌或调用 GitHub。"""

import re
import shutil
import subprocess
import sys
from copy import deepcopy
from pathlib import Path
from unittest.mock import Mock, patch

import pytest

# pytest 控制台入口不一定把仓库根目录加入搜索路径。
with patch.object(sys, "path", [str(Path(__file__).parents[1]), *sys.path]):
    from scripts import release_gate as gate

SHA = "a" * 40
CONTEXT = {
    "event": "workflow_dispatch",
    "repository": gate.REPO,
    "owner": gate.OWNER,
    "actor": gate.OWNER,
    "triggering_actor": gate.OWNER,
    "ref": "refs/heads/main",
    "sha": SHA,
    "candidate_sha": SHA,
}
JOBS = [
    ("ci.yml", "test"),
    ("tauri-ci.yml", "Windows npm and Cargo checks"),
    ("tauri-ci.yml", "Windows NSIS package check"),
]
BAD = [
    ("queued", None),
    ("in_progress", None),
    ("completed", "failure"),
    ("completed", "cancelled"),
    ("completed", "skipped"),
    ("completed", "neutral"),
    ("completed", "timed_out"),
    ("completed", None),
]
WORKFLOW = (Path(__file__).parents[1] / ".github/workflows/release.yml").read_text("utf-8")


@pytest.fixture
def facts() -> gate.Record:
    result: gate.Record = {
        "repository": {
            "full_name": gate.REPO,
            "owner": {"login": gate.OWNER, "type": "User"},
            "fork": False,
        },
        "comparison": "ahead",
    }
    for name, job in JOBS:
        run = {
            "repository": {"full_name": gate.REPO},
            "head_repository": {"full_name": gate.REPO},
            "head_branch": "main",
            "head_sha": SHA,
            "event": "push",
            "path": f".github/workflows/{name}",
            "created_at": "2026-01-01T00:00:00Z",
            "id": len(name),
            "run_attempt": 2,
            "status": "completed",
            "conclusion": "success",
            "jobs": [],
        }
        result.setdefault(name, [run])[0]["jobs"].append(
            {
                "name": job,
                "run_id": len(name),
                "run_attempt": 2,
                "head_sha": SHA,
                "status": "completed",
                "conclusion": "success",
            }
        )
    return result


@pytest.mark.parametrize("comparison", ["identical", "ahead", "behind", "diverged", "other", None])
def test_ancestry(facts: gate.Record, comparison: str | None) -> None:
    facts["comparison"] = comparison
    assert gate.evaluate_gate(CONTEXT, facts).ok == (comparison in ("ahead", "identical"))


@pytest.mark.parametrize(
    ("key", "value"),
    [
        *(("event", event) for event in ("push", "tag", "schedule", "pull_request")),
        ("repository", "fork/adaptive-window-manager"),
        ("owner", "other"),
        ("actor", "other"),
        ("triggering_actor", "other"),
        ("ref", "refs/heads/topic"),
        ("ref", "refs/tags/v1"),
        ("sha", "b" * 40),
        *(
            ("candidate_sha", sha)
            for sha in ("", SHA[:12], SHA.upper(), SHA + " ", SHA + "\n", ";id")
        ),
    ],
)
def test_context(facts: gate.Record, key: str, value: str) -> None:
    context = {**CONTEXT, key: value, "run_attempt": "2"}
    if key == "candidate_sha":
        context["sha"] = value
    assert not gate.evaluate_gate(context, facts).ok


@pytest.mark.parametrize("key", ["type", "login", "fork", "full_name"])
def test_owner(facts: gate.Record, key: str) -> None:
    repo = facts["repository"]
    target = repo if key in repo else repo["owner"]
    target[key] = True if key == "fork" else "Organization"
    assert not gate.evaluate_gate(CONTEXT, facts).ok


@pytest.mark.parametrize(("workflow", "name"), JOBS)
@pytest.mark.parametrize(("status", "conclusion"), [*BAD, ("missing", None), ("duplicate", None)])
def test_job(
    facts: gate.Record, workflow: str, name: str, status: str, conclusion: str | None
) -> None:
    jobs = facts[workflow][0]["jobs"]
    job = next(item for item in jobs if item["name"] == name)
    if status == "missing":
        jobs.remove(job)
    elif status == "duplicate":
        jobs.append(job)
    else:
        job.update(status=status, conclusion=conclusion)
    assert not gate.evaluate_gate(CONTEXT, facts).ok


@pytest.mark.parametrize("workflow", gate.REQUIRED)
@pytest.mark.parametrize(("status", "conclusion"), BAD)
def test_latest(facts: gate.Record, workflow: str, status: str, conclusion: str | None) -> None:
    runs = facts[workflow]
    newer = dict(runs[0], created_at="2026-01-02T00:00:00Z", status=status, conclusion=conclusion)
    runs.append(newer)
    assert not gate.evaluate_gate(CONTEXT, facts).ok
    runs.reverse()
    assert not gate.evaluate_gate(CONTEXT, facts).ok


@pytest.mark.parametrize(
    ("key", "value"),
    [
        ("head_sha", "b" * 40),
        ("event", "pull_request"),
        ("head_branch", "other"),
        ("path", ".github/workflows/other.yml"),
        ("repository", {"full_name": "fork/repo"}),
        ("head_repository", {"full_name": "fork/repo"}),
        ("run_attempt", 3),
        ("id", 123),
    ],
)
def test_source(facts: gate.Record, key: str, value: object) -> None:
    facts["ci.yml"][0][key] = value
    assert not gate.evaluate_gate(CONTEXT, facts).ok


def test_incomplete(facts: gate.Record) -> None:
    runs = facts["ci.yml"]
    runs.append(deepcopy(runs[0]))
    assert not gate.evaluate_gate(CONTEXT, facts).ok
    runs.clear()
    assert not gate.evaluate_gate(CONTEXT, facts).ok
    assert not gate.evaluate_gate(CONTEXT, {}).ok


def test_cli(facts: gate.Record, monkeypatch: pytest.MonkeyPatch, tmp_path: Path) -> None:
    output = tmp_path / "output"
    for key, value in CONTEXT.items():
        env = {"event": "GITHUB_EVENT_NAME", "owner": "GITHUB_REPOSITORY_OWNER"}
        env["candidate_sha"] = "CANDIDATE_SHA"
        monkeypatch.setenv(env.get(key, "GITHUB_" + key.upper()), value)
    monkeypatch.setenv("GITHUB_OUTPUT", str(output))
    monkeypatch.setenv("GITHUB_RUN_ATTEMPT", "2")
    responses = [facts["repository"]]
    for name in gate.REQUIRED:
        run = facts[name][0]
        jobs = run.pop("jobs")
        responses.append({"total_count": 1, "workflow_runs": [run]})
        responses.append({"total_count": len(jobs), "jobs": jobs})
    responses.append({"status": "identical"})
    api = Mock(side_effect=[subprocess.CalledProcessError(1, "gh"), *responses])
    monkeypatch.setattr(gate, "api", api)
    assert gate.main() == 1
    assert not output.exists()
    assert gate.main() == 0
    assert output.read_text() == f"sha={SHA}\nshort_sha={SHA[:12]}\n"
    assert api.call_args.args == (f"/compare/{SHA}...main",)
    assert "/attempts/2/jobs" in api.call_args_list[3].args[0]
    monkeypatch.setenv("GITHUB_TRIGGERING_ACTOR", "other")
    assert gate.main() == 1
    assert output.read_text().count("short_sha=") == 1


def test_trigger_and_permissions() -> None:
    header, jobs = WORKFLOW.split("\njobs:\n")
    trigger = header.split("\non:\n")[1].split("\npermissions:")[0]
    assert re.findall(r"^  (\S+):", trigger, re.M) == ["workflow_dispatch"]
    assert "required: true" in trigger
    assert "\npermissions:\n  contents: read\n\nconcurrency:" in header
    assert "group: release-beta\n  cancel-in-progress: false" in header
    before, release = jobs.split("\n  release:\n")
    assert before.startswith("  gate:\n    runs-on: ubuntu-latest")
    assert "permissions:\n      contents: read\n      actions: read\n    steps:" in before
    assert release.startswith("    needs: gate\n")
    assert "permissions:\n      contents: write\n      actions: read\n    timeout" in release
    assert WORKFLOW.count("contents: write") == 1
    assert WORKFLOW.count("permissions:") == 3


def test_publish_order_and_limits() -> None:
    for forbidden in (
        "push:",
        "tags:",
        "v*",
        "gh release edit",
        "git tag",
        "git push",
        "--force",
        "gh release delete",
        "softprops",
        "beta-latest",
    ):
        assert forbidden not in WORKFLOW.split("\non:\n")[1]
    assert [line for line in WORKFLOW.splitlines() if "${{ inputs." in line] == [
        "  CANDIDATE_SHA: ${{ inputs.candidate_sha }}"
    ]
    first, build, publish = WORKFLOW.split("run: python scripts/release_gate.py")
    assert "gate:" in first and "校验构建产物" in build
    assert '$tag = "beta-$env:SHORT_SHA"' in publish
    assert publish.index("if (@(Find-Beta).Count)") < publish.index("gh release create")
    assert "gh release create $tag --draft --prerelease --target $env:SHA" in publish
    upload, final = publish.split("python scripts/release_gate.py")
    assert "gh release create" in upload and "Assert-TagAbsent" in upload
    check, cleanup = final.split("gh api --method PATCH $path -F draft=false")
    assert (
        check.index("Find-Beta") < check.index("Assert-TagAbsent") < check.index("Assert-OwnDraft")
    )
    assert '$path = "$repo/releases/$releaseId"' in publish
    assert publish.count("DELETE") == 1
    assert "$item.draft -is [bool]" in publish and "$item.body -ceq $marker" in publish
    assert check.strip().endswith("$publishStarted = $true")
    assert cleanup.strip().startswith("} catch {\n            $original = $_")
    warning, removal = cleanup.split("} else {", 1)
    assert "if ($publishStarted)" in warning and "Write-Warning" in warning
    assert removal.index("Find-OwnId") < removal.index("Assert-OwnDraft") < removal.index("DELETE")
    assert removal.strip().endswith("throw $original\n          }")


# 模拟服务端状态变化。清空子进程 PATH，避免调用真实 gh。
SIMULATOR = r"""
$env:PATH = ''
[Console]::OutputEncoding = [Text.Encoding]::UTF8
$PSStyle.OutputRendering = 'PlainText'
$env:GITHUB_REPOSITORY = 'owner/repo'
$env:SHA = 'a' * 40
$env:SHORT_SHA = 'a' * 12
$script:record = $null
$script:events = ''
function python {
    if ($args[0] -ne 'scripts/release_gate.py' -or !$script:record) { throw 'wrong gate' }
    $script:events += 'gate'
    if ($case -eq 'replaced') { $script:record.id = 73 }
    if ($case -eq 'missing') { $script:record = $null }
    $global:LASTEXITCODE = $gateCode
}
function gh {
    $command = $args -join ' '
    if ($command -like 'api --paginate *') {
        if ($script:record) { $script:record | ConvertTo-Json -Compress }
        elseif ($case -eq 'exists') { '{"id":1}' }
        if ($case -eq 'collision' -and $script:record) { '{"id":7}' }
        if ($case -eq 'duplicate' -and $script:events -eq 'creategate') {
            $copy = $script:record.Clone()
            $copy.id = 73
            $copy | ConvertTo-Json -Compress
        }
    } elseif ($command -like 'api */git/matching-refs/*') {
        if ($case -eq 'tag' -or ($case -eq 'lateTag' -and $script:record)) { "refs/tags/$tag" }
    } elseif ($command -like 'release create *') {
        $script:events += 'create'
        $script:record = @{
            id = 42; draft = $true; body = $marker; tag_name = $tag; target_commitish = $env:SHA
        }
        if ($case -eq 'upload') { throw 'upload' }
        if ($case -eq 'foreign') { $script:record.body = 'other' }
        if ($case -eq 'badId') { $script:record.id = '42' }
    } elseif ($command -eq 'api --method PATCH repos/owner/repo/releases/42 -F draft=false') {
        $script:events += 'patch'
        if ($case -eq 'patchError') { throw 'patch failed' }
        $script:record.draft = $false
        if ($case -eq 'lost') { throw 'lost response' }
    } elseif ($command -eq 'api repos/owner/repo/releases/42') {
        if ($case -eq 'changed') { $script:record.target_commitish = 'other' }
        if ($case -eq 'wrongId') { $script:record.id = 99 }
        $script:events += 'read'
        if ($case -eq 'readError') { throw 'read failed' }
        if ($case -eq 'mismatch') { $script:record.body = 'other' }
        $script:record | ConvertTo-Json -Compress
    } elseif ($command -eq 'api --method DELETE repos/owner/repo/releases/42') {
        $script:events += 'delete'
        if ($case -eq 'deleteError') { throw 'delete failed' }
    } elseif ($command -like '*DELETE*') {
        $script:events += 'unexpected-delete'
    } else { throw "unexpected $command" }
}
"""


def final_gate_code(case: str, facts: gate.Record) -> int:
    facts["comparison"] = case if case in ("ahead", "diverged") else "identical"
    if case in {
        "failure",
        "readError",
        "mismatch",
        "duplicate",
        "replaced",
        "missing",
        "deleteError",
    }:
        facts["ci.yml"][0]["conclusion"] = "failure"
    return int(not gate.evaluate_gate(CONTEXT, facts).ok)


@pytest.mark.skipif(not shutil.which("pwsh"), reason="需要 PowerShell 7")
@pytest.mark.parametrize(
    ("case", "expected"),
    [
        ("success", "creategatereadpatch"),
        ("ahead", "creategatereadpatch"),
        ("diverged", "creategatereaddeletefailed"),
        ("failure", "creategatereaddeletefailed"),
        ("lateTag", "creategatereaddeletefailed"),
        ("collision", "creategatereaddeletefailed"),
        ("changed", "creategatereadfailed"),
        ("wrongId", "creategatereadfailed"),
        ("badId", "createfailed"),
        ("exists", "failed"),
        ("tag", "failed"),
        ("upload", "createreaddeletefailed"),
        ("foreign", "createfailed"),
        ("lost", "creategatereadpatchfailed"),
        ("patchError", "creategatereadpatchfailed"),
        ("readError", "creategatereadfailed"),
        ("mismatch", "creategatereadfailed"),
        ("duplicate", "creategatefailed"),
        ("replaced", "creategatefailed"),
        ("missing", "creategatefailed"),
        ("deleteError", "creategatereaddeletefailed"),
    ],
)
def test_draft(case: str, expected: str, tmp_path: Path, facts: gate.Record) -> None:
    code = final_gate_code(case, facts)
    dist = tmp_path / "dist"
    dist.mkdir()
    (dist / "AdaptiveWM-Setup-test.exe").touch()
    body = WORKFLOW.rsplit("run: |", 1)[1]
    script = tmp_path / "simulate.ps1"
    script.write_text(
        SIMULATOR
        + f"$case = '{case}'\n$gateCode = {code}\ntry {{\n"
        + body
        + "\n} catch { $script:events += 'failed'; Write-Output $_.Exception.Message }"
        "\nWrite-Output $script:events",
        encoding="utf-8",
    )
    result = subprocess.run(
        ["pwsh", "-NoProfile", "-File", str(script)],
        cwd=tmp_path,
        capture_output=True,
        check=True,
        timeout=20,
    )
    *messages, events = result.stdout.decode().splitlines()
    assert events == expected
    if case in ("lost", "patchError"):
        assert messages[-1] == ("lost response" if case == "lost" else "patch failed")
        assert "42" in messages[0] and "beta-aaaaaaaaaaaa" in messages[0]
        assert "请人工核对该发行是否已公开" in messages[0]
    if code:
        assert messages[-1] == "公开前门禁拒绝"
        if case not in ("failure", "diverged"):
            assert "清理" in messages[0]
    if case == "upload":
        assert messages[-1] == "upload"
