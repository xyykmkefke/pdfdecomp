#!/usr/bin/env python3
"""Rerun failed or cancelled GitHub Actions jobs (for example macOS runner queue cancellations)."""
from __future__ import annotations

import argparse
import json
import subprocess
import sys

FAILED_CONCLUSIONS = {
    "failure",
    "cancelled",
    "timed_out",
    "startup_failure",
    "action_required",
}


def gh(*args: str) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        ["gh", *args],
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
    )


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--run-id", help="workflow run id; defaults to latest run on the branch")
    parser.add_argument("--workflow", default="ci.yml")
    parser.add_argument("--branch", default="main")
    parser.add_argument("--watch", action="store_true", help="watch the run after triggering the rerun")
    parser.add_argument("--dry-run", action="store_true")
    args = parser.parse_args()

    if not args.run_id:
        listed = gh(
            "run", "list",
            "--workflow", args.workflow,
            "--branch", args.branch,
            "--limit", "1",
            "--json", "databaseId,headSha,status,conclusion,displayTitle,createdAt",
        )
        if listed.returncode != 0:
            print(listed.stderr.strip() or "gh run list failed", file=sys.stderr)
            return listed.returncode or 1
        runs = json.loads(listed.stdout or "[]")
        if not runs:
            print(f"no runs found for workflow={args.workflow} branch={args.branch}", file=sys.stderr)
            return 1
        run = runs[0]
        run_id = str(run["databaseId"])
        print(f"run {run_id} {run.get('headSha', '')[:7]} {run.get('status')} {run.get('conclusion')} {run.get('displayTitle', '')}".rstrip())
    else:
        run_id = args.run_id
        run = None

    viewed = gh("run", "view", run_id, "--json", "status,conclusion,headSha,url,jobs")
    if viewed.returncode != 0:
        print(viewed.stderr.strip() or f"gh run view {run_id} failed", file=sys.stderr)
        return viewed.returncode or 1
    data = json.loads(viewed.stdout)
    jobs = data.get("jobs") or []
    failed_jobs = [
        job.get("name", "?")
        for job in jobs
        if (job.get("conclusion") or "") in FAILED_CONCLUSIONS
    ]
    if not failed_jobs:
        print(f"run {run_id}: no failed/cancelled jobs (status={data.get('status')} conclusion={data.get('conclusion')})")
        return 0
    print(f"run {run_id}: failed/cancelled jobs: {', '.join(failed_jobs)}")
    cmd = ["gh", "run", "rerun", run_id, "--failed"]
    if args.dry_run:
        print("dry-run:", " ".join(cmd))
        return 0
    rerun = gh("run", "rerun", run_id, "--failed")
    if rerun.returncode != 0:
        print(rerun.stderr.strip() or "gh run rerun failed", file=sys.stderr)
        return rerun.returncode or 1
    print(f"triggered rerun for run {run_id}")
    if args.watch:
        watch = subprocess.run(["gh", "run", "watch", run_id, "--exit-status"])
        return watch.returncode
    return 0


if __name__ == "__main__":
    sys.exit(main())
