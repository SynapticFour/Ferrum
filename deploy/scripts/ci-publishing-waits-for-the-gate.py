#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Every job that publishes waits for the CI gate.

`release.yml` and `ghcr.yml` fire on a `v*` tag and are the two ways anything built here
reaches a server. Both now start with a job that refuses the release unless CI passed for
that exact commit.

A gate holds only what is placed behind it. Add a job to either workflow -- another image
variant, another artefact -- and it runs in parallel with the gate unless someone
remembers `needs:`. Nothing in the YAML says the omission was a mistake, and the symptom
is silence: the release publishes, exactly as before, and the gate reports success beside
it. That is the failure this check exists for, and it is the one a reviewer is least
likely to see.

So: every job in those two workflows must either be the gate, or reach it through its
`needs` chain.
"""
from __future__ import annotations

import pathlib
import sys

try:
    import yaml
except ModuleNotFoundError:  # pragma: no cover - CI installs it
    sys.exit(
        "ci-publishing-waits-for-the-gate: pyyaml is not installed. "
        "Install it rather than skipping this check: a skipped gate check is the "
        "same as no gate check."
    )

ROOT = pathlib.Path(__file__).resolve().parents[2]
GATE = "ci-was-green-for-this-commit"
WORKFLOWS = ("release.yml", "ghcr.yml")


def needs_of(job: dict) -> list[str]:
    needs = job.get("needs") or []
    return [needs] if isinstance(needs, str) else list(needs)


def main() -> int:
    problems: list[str] = []
    checked = 0

    for name in WORKFLOWS:
        path = ROOT / ".github" / "workflows" / name
        if not path.exists():
            problems.append(f"{name}: not found -- if it was renamed, update this check")
            continue
        jobs = (yaml.safe_load(path.read_text()) or {}).get("jobs") or {}
        if GATE not in jobs:
            problems.append(
                f"{name}: has no job named {GATE!r}. Either the gate was removed, or it "
                f"was renamed and every needs: still pointing at the old name is now "
                f"pointing at nothing"
            )
            continue

        # Which jobs reach the gate, following needs: as far as it goes.
        reaches: dict[str, bool] = {}

        def resolve(job_name: str, seen: frozenset[str] = frozenset()) -> bool:
            if job_name == GATE:
                return True
            if job_name in reaches:
                return reaches[job_name]
            if job_name in seen:  # a cycle is GitHub's error to report, not ours
                return False
            got = any(
                resolve(parent, seen | {job_name})
                for parent in needs_of(jobs.get(job_name) or {})
            )
            reaches[job_name] = got
            return got

        for job_name in jobs:
            if job_name == GATE:
                continue
            checked += 1
            if not resolve(job_name):
                problems.append(
                    f"{name}: job {job_name!r} does not wait for {GATE!r}. It would run, "
                    f"and publish, for a commit CI has not passed -- add "
                    f"`needs: {GATE}` or chain it behind a job that has it"
                )

    for line in problems:
        print(f"ci-publishing-waits-for-the-gate: FAIL {line}")
    if problems:
        return 1
    print(
        f"ci-publishing-waits-for-the-gate: ok ({checked} job(s) across "
        f"{len(WORKFLOWS)} workflow(s) all reach {GATE})"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
