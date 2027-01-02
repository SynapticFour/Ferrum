# SPDX-License-Identifier: Apache-2.0
"""The data manager's part: a workspace for the study, the BAM files into it, and samples.tsv.

  store_reads.py FERRUM TOKEN FOLDER         store; writes FOLDER/samples.tsv and FOLDER/workspace
  store_reads.py FERRUM TOKEN FOLDER SUB     let the person SUB read the workspace
"""

import json
import subprocess
import sys
from pathlib import Path

ferrum, token, folder = sys.argv[1], sys.argv[2], Path(sys.argv[3])


def ask(path, *args):
    done = subprocess.run(["curl", "-sS", "--fail-with-body", "-H", f"Authorization: Bearer {token}", *args, ferrum + path],
                          capture_output=True, text=True)
    if done.returncode:
        sys.exit(f"{path}: {done.stdout}{done.stderr}")
    return json.loads(done.stdout or "null")


def post(path, body):
    return ask(path, "-H", "Content-Type: application/json", "-d", json.dumps(body))


if len(sys.argv) > 4:
    print(post(f"/workspaces/v1/workspaces/{(folder / 'workspace').read_text()}/members", {"sub": sys.argv[4], "role": "viewer"}))
else:
    workspace = post("/workspaces/v1/workspaces", {"name": "Invented study with reads"})["id"]
    (folder / "workspace").write_text(workspace)
    ids = {}
    for name in ("P1-T.bam", "P1-T.bam.bai", "P1-N.bam", "P1-N.bam.bai"):
        ids[name] = ask("/api/v1/drs/ingest/file", "-F", f"workspace_id={workspace}", "-F", "encrypt=true", "-F", f"file=@{folder / name}")["id"]
    (folder / "samples.tsv").write_text(f"SAMPLE_ID\tREADS\tNORMAL\nP1-T\t{ids['P1-T.bam']}\t{ids['P1-N.bam']}\n")
    print("stored", ids)
