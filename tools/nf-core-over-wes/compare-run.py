#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Run a Nextflow pipeline twice, by itself and through Ferrum's WES, and compare the results.

By itself it reads the sample files from their addresses. Through Ferrum every sample file is stored
first, encrypted, and the sample table names `drs://` in its place. The pipeline is not changed.

    compare-run.py --pipeline URL --revision TAG --profile test,docker --table CSV-ADDRESS \\
        --same '*.consensus.fa' --same variants_long_table.csv --out DIR

--same: results that have to exist and be equal byte by byte. All other files are only counted: many
contain a date, a path or a random order. Exit 0 if the run through Ferrum completed, wrote files of
the same names, the named results are equal, and Ferrum's origin graph names every sample file.

FERRUM_URL: address of the gateway (default http://127.0.0.1:8080), which has to run on this machine
with FERRUM_WES_EXECUTOR=local. Nextflow has to be on the PATH.
"""

import argparse
import csv
import hashlib
import io
import json
import os
import subprocess
import sys
import time
import urllib.error
import urllib.request
import uuid
from pathlib import Path

BASE = os.environ.get("FERRUM_URL", "http://127.0.0.1:8080").rstrip("/")
END = {"COMPLETE", "EXECUTOR_ERROR", "SYSTEM_ERROR", "CANCELED", "PREEMPTED"}


def ask(path, form=None):
    """GET, or POST of a multipart form: name -> text, or (file name, bytes)."""
    request = urllib.request.Request(BASE + path)
    if form is not None:
        edge, body = uuid.uuid4().hex, b""
        for name, value in form.items():
            file, content = value if isinstance(value, tuple) else (None, value.encode())
            body += f'--{edge}\r\nContent-Disposition: form-data; name="{name}"'.encode()
            body += (f'; filename="{file}"' if file else "").encode() + b"\r\n\r\n" + content + b"\r\n"
        request.data = body + f"--{edge}--\r\n".encode()
        request.add_header("Content-Type", f"multipart/form-data; boundary={edge}")
    try:
        with urllib.request.urlopen(request, timeout=900) as answer:
            return json.load(answer)
    except urllib.error.HTTPError as e:
        sys.exit(f"{path} answered {e.code}: {e.read()[:800].decode(errors='replace')}")


def store_samples(table):
    """Every address in the table becomes an encrypted object. Returns the new table and the ids."""
    ids = {}
    rows = list(csv.reader(io.StringIO(table)))
    for row in rows[1:]:
        for i, cell in enumerate(row):
            if "://" not in cell:
                continue
            if cell not in ids:
                with urllib.request.urlopen(cell, timeout=900) as r:
                    content = r.read()
                made = ask("/api/v1/drs/ingest/file", {"encrypt": "true", "file": (cell.rsplit("/", 1)[-1], content)})
                ids[cell] = made["id"]
                print(f"stored {cell.rsplit('/', 1)[-1]}, {len(content)} bytes, as {made['id']}", flush=True)
            row[i] = ask(f"/ga4gh/drs/v1/objects/{ids[cell]}")["self_uri"]
    out = io.StringIO()
    csv.writer(out, lineterminator="\n").writerows(rows)
    return out.getvalue(), sorted(ids.values())


def through_ferrum(a, table):
    given, ids = store_samples(table)
    run = ask("/ga4gh/wes/v1/runs", {
        "workflow_type": "Nextflow",
        "workflow_type_version": "DSL2",
        "workflow_url": a.pipeline,
        "workflow_engine_parameters": json.dumps({"profile": a.profile, **({"revision": a.revision} if a.revision else {})}),
        "workflow_params": json.dumps({"input": "samples.csv", "outdir": "results"}),
        "workflow_attachment": ("samples.csv", given.encode()),
    })["run_id"]
    print(f"Ferrum run {run}", flush=True)
    while (state := ask(f"/ga4gh/wes/v1/runs/{run}/status")["state"]) not in END:
        time.sleep(10)
    graph = ask(f"/api/v1/wes/runs/{run}/provenance")["graph"]
    named = {n["id"] for n in graph["nodes"] if n["type"] == "drs_object"}
    return run, state, sorted(set(ids) - named), len(ids)


def alone(a, table, folder):
    folder.mkdir(parents=True)
    (folder / "samples.csv").write_text(table)
    with open(folder / "nextflow.txt", "w") as log:
        code = subprocess.run(
            ["nextflow", "run", a.pipeline, *(["-r", a.revision] if a.revision else []), "-profile", a.profile,
             "--input", "samples.csv", "--outdir", "results"],
            cwd=folder, stdout=log, stderr=subprocess.STDOUT).returncode
    return code


def files(folder):
    return {p.relative_to(folder).as_posix(): p for p in folder.rglob("*")
            if p.is_file() and "pipeline_info" not in p.relative_to(folder).parts}


def sha(path):
    with open(path, "rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    for name in ("pipeline", "revision", "profile", "table", "out"):
        ap.add_argument(f"--{name}", required=name != "revision", default="")
    ap.add_argument("--same", action="append", default=[])
    ap.add_argument("--runs-dir", required=True, help="Ferrum's FERRUM_WES_WORK_DIR")
    a = ap.parse_args()
    out = Path(a.out).resolve()
    with urllib.request.urlopen(a.table, timeout=60) as r:
        table = r.read().decode()

    run, state, missing, samples = through_ferrum(a, table)
    folder = Path(a.runs_dir) / run
    if state != "COMPLETE":
        for name in ("stdout.txt", "stderr.txt"):
            print(f"== {name}\n" + "\n".join((folder / name).read_text(errors="replace").splitlines()[-60:]))
        sys.exit(f"the run through Ferrum ended as {state}")
    (out / "run-id.txt").write_text(run + "\n")
    if alone(a, table, out / "alone"):
        print((out / "alone/nextflow.txt").read_text(errors="replace")[-4000:])
        sys.exit("Nextflow alone failed, so there is nothing to compare")

    one, two = files(out / "alone/results"), files(folder / "results")
    both = sorted(one.keys() & two.keys())
    equal = {n for n in both if sha(one[n]) == sha(two[n])}
    bad = [f"only alone: {n}" for n in sorted(one.keys() - two.keys())]
    bad += [f"only through Ferrum: {n}" for n in sorted(two.keys() - one.keys())]
    bad += [f"not in the origin graph: {i}" for i in missing]
    lines = [f"# {a.pipeline} {a.revision}", "",
             f"{samples} sample files stored in Ferrum with Crypt4GH, named as `drs://` in the sample table. "
             "The pipeline is unchanged. Compared with Nextflow alone.", "",
             "| Result | Files | Equal |", "|---|---|---|"]
    for pattern in a.same:
        found = [n for n in both if Path(n).match(pattern)]
        good = [n for n in found if n in equal]
        lines.append(f"| `{pattern}` | {len(found)} | {len(good)} |")
        if not found:
            bad.append(f"no result is called {pattern}")
        bad += [f"different: {n}" for n in found if n not in equal]
    lines += [f"| all files | {len(both)} | {len(equal)} |", ""]
    others = [n for n in both if n not in equal]
    lines += ["Different, for example because of a date, a path or a random order:", ""] + [f"- `{n}`" for n in others[:40]]
    if len(others) > 40:
        lines.append(f"- and {len(others) - 40} more")
    lines += ["", *[f"- **{b}**" for b in bad], "", "RESULT: " + ("FAIL" if bad else "PASS")]
    (out / "RESULT.md").write_text("\n".join(lines) + "\n")
    print("\n".join(lines))
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
