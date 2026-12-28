#!/usr/bin/env python3
"""Checks that the CI jobs whose conclusion is the formal verdict cannot be fed by the build jobs.

A build job runs project code, which can upload artifacts and save cache entries. A verify job must
therefore run on a fresh GitHub-hosted runner, build no proof module, restore no cache, read no
output of a build job and keep downloaded artifacts out of the checkout. Its steps may spell out no
`lake` and no `mise` command; Mathlib comes from
formal/Extracted/scripts/fetch-mathlib.sh, which checks its digest.
"""

from __future__ import annotations

import importlib.util
import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
BUILD_JOBS = ("formal-build", "formal-test", "formal-extract", "formal-extract-test")
# A check script without `verify` runs the build half too; the test suites build tampered proofs.
BUILDS = re.compile(
    r"(?<![\w.-])lake(?![\w.-])(?:[ \t]+[\w:+-]+)?"
    # Any mise command: `mise <task>` is `mise run`, and a task or `mise x` would hide its `lake`.
    r"|(?<![\w.-])mise(?![\w./-])"
    r"|check-(?:gate|axioms)\.sh(?![ \t]+verify\b)|test-gate\.sh|test-gates\.sh[ \t]+axioms"
)
OUTSIDE_CHECKOUT = "${{ runner.temp }}/"
# Each must be reported, so that a weakened rule fails the check itself.
FORBIDDEN_STEPS = (
    {"run": "bash formal/scripts/check-gate.sh --formal-dir formal"},
    {"run": "bash formal/Extracted/scripts/check-axioms.sh"},
    {"run": "cd formal && lake build"},
    {"run": "lake env lean Proofs.lean"},
    {"run": "lake exe cache get"},
    {"run": "mise run formal:extract"},
    {"run": "mise formal:extract"},
    {"run": "mise -q run formal:extract"},
    {"run": "mise --cd formal run formal:extract"},
    {"run": "mise tasks run formal:extract"},
    {"uses": "jdx/mise-action@v0"},
    {"uses": "jdx/mise-action@v0", "with": {"cache": True}},
    {"uses": "actions/cache@v0"},
    {"uses": "actions/setup-python@v0", "with": {"cache": "pip"}},
    {"uses": "actions/download-artifact@v0", "with": {"path": "."}},
    {"uses": "actions/download-artifact@v0"},
)
VERIFY_JOBS = {
    "ci.yml": ("formal-verify", "formal-extract-verify"),
    "formal.yml": ("formal-extract-verify",),
}


def yaml_loader():
    spec = importlib.util.spec_from_file_location("trace_check", Path(__file__).with_name("trace-check.py"))
    sys.dont_write_bytecode = True
    module = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = module
    spec.loader.exec_module(module)
    return module.load_yaml


load_yaml = yaml_loader()


def steps_of(steps: list[dict]):
    """Yields every step, following local composite actions."""
    for step in steps:
        yield step
        uses = step.get("uses", "")
        if uses.startswith("./"):
            yield from steps_of(load_yaml(ROOT / uses / "action.yml")["runs"]["steps"])


def step_problems(step: dict):
    uses = step.get("uses", "")
    options = step.get("with", {})
    action = uses.split("@")[0]
    # mise-action caches unless told not to.
    if action == "jdx/mise-action":
        if options.get("cache") not in (False, "false"):
            yield f"restores a cache: {uses}"
    elif "cache" in action or "cache" in options:
        yield f"restores a cache: {uses}"
    if action == "actions/download-artifact":
        path = str(options.get("path", ""))
        if not path.startswith(OUTSIDE_CHECKOUT) or ".." in path:
            yield f"downloads an artifact outside {OUTSIDE_CHECKOUT}: path '{path}'"
    if found := BUILDS.search(step.get("run", "").replace("\\\n", " ")):
        yield f"may run project code: {found.group(0)}"


def problems_of(job: dict):
    if not str(job.get("runs-on", "")).startswith("ubuntu-"):
        yield "does not run on a GitHub-hosted ubuntu runner"
    steps = list(steps_of(job.get("steps", [])))
    for step in steps:
        yield from step_problems(step)
    text = json.dumps([job, steps])
    for build in BUILD_JOBS:
        if f"needs.{build}.outputs" in text:
            yield f"reads an output of {build}"


def main() -> int:
    failures = [f"self-check: {step} is not reported" for step in FORBIDDEN_STEPS if not any(step_problems(step))]
    for workflow, names in VERIFY_JOBS.items():
        jobs = load_yaml(ROOT / ".github" / "workflows" / workflow)["jobs"]
        for name in names:
            found = problems_of(jobs[name]) if name in jobs else iter(["is missing"])
            failures += [f"{workflow}: {name} {problem}" for problem in found]
    for failure in failures:
        print(f"::error::check-isolation: {failure}", file=sys.stderr)
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
