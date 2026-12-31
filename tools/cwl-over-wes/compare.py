#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Compare two results of the CWL conformance tests, test by test.

    compare.py [--not-worse] conformance_tests.yaml ALONE THROUGH [LOG]

ALONE is cwltool by itself, THROUGH is the same through Ferrum: for each, NAME.xml (--junit-xml) and
NAME.txt (what cwltest printed). LOG is what FERRUM_CWL_LOG wrote.
Exit 0 only if every test ended the same way, all required tests that pass alone also pass through
Ferrum, and no run failed because Ferrum could not be used. The last point matters: a test that has
to fail would otherwise pass when Ferrum is not even running.

--not-worse: a test may pass through Ferrum and fail alone. For inputs behind an address, where
Ferrum gives cwltool more than a plain web server does.
"""

import collections
import re
import sys
import xml.etree.ElementTree as ET
from pathlib import Path


def printed_failures(path):
    """Failed tests as cwltest printed them. Its XML file calls a test passed that had to fail and
    did not (seen with cwltest 2.7), so the XML alone is not enough."""
    text = Path(path).read_text(encoding="utf-8", errors="replace")
    found = re.findall(r"^Test (\d+) failed: (?:.*?--quiet )?(.*)$", text, re.MULTILINE)
    return {f"{number} {command}" for number, command in found}


def results(path):
    """How each test ended. Some tests share one description, so there is a list for each."""
    found = collections.defaultdict(list)
    for case in ET.parse(path).getroot().iter("testcase"):
        kind = next((c.tag for c in case if c.tag in ("failure", "error", "skipped")), "pass")
        found[case.get("name")].append(kind)
    return {name: sorted(kinds) for name, kinds in found.items()}


def tests(path):
    from ruamel.yaml import YAML  # comes with cwltest

    for entry in YAML(typ="safe", pure=True).load(path):
        if "$import" in entry:
            yield from tests(path.parent / entry["$import"])
        else:
            yield entry


def main():
    not_worse = "--not-worse" in sys.argv
    if not_worse:
        sys.argv.remove("--not-worse")
    listing = Path(sys.argv[1])
    alone, through = (results(f"{name}.xml") for name in sys.argv[2:4])
    failed = [printed_failures(f"{name}.txt") for name in sys.argv[2:4]]
    required = {t["doc"].replace("\n", " ").strip() for t in tests(listing) if "required" in t["tags"]}
    bad, better = [], []
    print("| | passed | failed | not supported |\n|---|---|---|---|")
    for title, found, printed in (
        ("cwltool alone", alone, failed[0]),
        ("through Ferrum", through, failed[1]),
    ):
        n = collections.Counter(k for kinds in found.values() for k in kinds)
        unseen = len(printed) - n["failure"] - n["error"]
        print(f"| {title} | {n['pass'] - unseen} | {len(printed)} | {n['skipped']} |")
    print()
    for test in sorted(failed[0] ^ failed[1]):
        where = "alone" if test in failed[0] else "through Ferrum"
        (better if not_worse and test in failed[0] else bad).append(f"failed only {where}: {test}")
    for name in sorted(alone.keys() | through.keys()):
        if alone.get(name) != through.get(name):
            only_better = through.get(name, []).count("pass") > alone.get(name, []).count("pass")
            (better if not_worse and only_better else bad).append(f"different: {name}: alone {alone.get(name)}, through Ferrum {through.get(name)}")
    clean = lambda found: {n.replace("\n", " ").strip(): k for n, k in found.items()}  # noqa: E731
    alone_required, through_required = clean(alone), clean(through)
    neither = []
    for name in sorted(required):
        if name not in through_required:
            bad.append(f"required and not run: {name}")
        elif set(through_required[name]) != {"pass"}:
            same = set(alone_required.get(name, [])) != {"pass"}
            (neither if same else bad).append(f"required and not passed: {name}")
    print(f"Required tests: {len(required)}, passed through Ferrum: {len(required) - len(neither) - sum('required' in b for b in bad)}\n")
    if len(sys.argv) > 4:
        codes = [line.split("\t")[0] for line in Path(sys.argv[4]).read_text().splitlines()]
        broken = codes.count("70")
        print(f"Runs through Ferrum: {len(codes)}, of them {broken} that Ferrum could not take or finish.\n")
        if broken or not codes:
            bad.append("Ferrum could not be used for every run")
    for title, lines in (("Not passed either way, required:", neither), ("Better through Ferrum:", better)):
        if lines:
            print(title + "\n" + "\n".join(f"- {line}" for line in lines) + "\n")
    print("\n".join(f"- {line}" for line in bad) or "No test ended worse through Ferrum.")
    print("\nRESULT: " + ("FAIL" if bad else "PASS"))
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
