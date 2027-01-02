#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Gives every variant of a cBioPortal study a link to the reads behind it.

  add_reads_links.py --study STUDY-FOLDER --samples samples.tsv --viewer https://reads.example.org/

Reads the study's meta_mutations.txt and the mutation file it names, and writes both again with one
more column, "Reads Link". cBioPortal shows such a column as plain text; viewer/cbioportal-links.js,
which cBioPortal loads by its own setting, turns it into a link. cBioPortal itself stays unchanged.
Run it before metaImport.py. Running it again replaces the links.

samples.tsv: a header line, then one line for each sample, separated by tabs:
  SAMPLE_ID   READS     NORMAL
  P1-T        01ABC...  01DEF...     ids of the BAM files in Ferrum; NORMAL may be empty
Samples that are not listed get no link. The link holds no secret: Ferrum asks who is looking.
"""

import argparse
import csv
import sys
from pathlib import Path
from urllib.parse import urlencode

NAMESPACE, COLUMN = "Reads", "Reads.link"
NEEDED = ["Tumor_Sample_Barcode", "Chromosome", "Start_Position", "Reference_Allele", "Tumor_Seq_Allele2"]
BUILDS = {"37": "GRCh37", "hg19": "GRCh37", "GRCh37": "GRCh37", "38": "GRCh38", "hg38": "GRCh38", "GRCh38": "GRCh38"}


def read_samples(path):
    with open(path, newline="", encoding="utf-8") as f:
        rows = csv.DictReader(f, delimiter="\t")
        return {r["SAMPLE_ID"]: (r["READS"], r.get("NORMAL") or "") for r in rows if r.get("READS")}


def link(row, samples, viewer):
    sample = row["Tumor_Sample_Barcode"]
    if sample not in samples or not row["Start_Position"].isdigit():
        return ""
    reads, normal = samples[sample]
    query = {"reads": reads, "normal": normal, "chr": row["Chromosome"], "pos": row["Start_Position"],
             "ref": row["Reference_Allele"], "alt": row["Tumor_Seq_Allele2"], "sample": sample,
             "build": BUILDS.get(row.get("NCBI_Build", ""), "GRCh37")}
    return f"[Show reads]({viewer}#{urlencode({k: v for k, v in query.items() if v})})"


def rewrite_mutations(path, samples, viewer):
    """The file with the link column. Comment lines stay; quotes are ordinary characters in a MAF."""
    lines = path.read_text(encoding="utf-8").splitlines()
    comments = [x for x in lines if x.startswith("#")]
    rows = [x.split("\t") for x in lines if x and not x.startswith("#")]
    head = rows[0]
    missing = [c for c in NEEDED if c not in head]
    if missing:
        sys.exit(f"{path}: no column {', '.join(missing)}")
    keep = [i for i, name in enumerate(head) if name.lower() != COLUMN.lower()]
    out, linked = comments + ["\t".join([head[i] for i in keep] + [COLUMN])], 0
    for cells in rows[1:]:
        cells += [""] * (len(head) - len(cells))
        url = link(dict(zip(head, cells)), samples, viewer)
        linked += bool(url)
        out.append("\t".join([cells[i] for i in keep] + [url]))
    path.write_text("\n".join(out) + "\n", encoding="utf-8")
    return linked, len(rows) - 1


def rewrite_meta(path):
    lines = path.read_text(encoding="utf-8").splitlines()
    meta = {k.strip(): v.strip() for k, _, v in (x.partition(":") for x in lines if ":" in x)}
    names = [n.strip() for n in meta.get("namespaces", "").split(",") if n.strip()]
    if NAMESPACE.lower() not in [n.lower() for n in names]:
        lines = [x for x in lines if not x.startswith("namespaces:")] + ["namespaces: " + ", ".join([*names, NAMESPACE])]
        path.write_text("\n".join(lines) + "\n", encoding="utf-8")
    return meta["data_filename"]


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--study", required=True, type=Path)
    ap.add_argument("--samples", required=True, type=Path)
    ap.add_argument("--viewer", required=True, help="address of the page in viewer/")
    ap.add_argument("--meta", default="meta_mutations.txt", help="name of the meta file, if it is another")
    a = ap.parse_args()
    if not a.viewer.startswith(("https://", "http://")) or any(c in a.viewer for c in "#() "):
        sys.exit("--viewer has to be a plain http or https address")
    data = rewrite_meta(a.study / a.meta)
    linked, total = rewrite_mutations(a.study / data, read_samples(a.samples), a.viewer)
    print(f"{linked} of {total} variants have a link to their reads")


if __name__ == "__main__":
    main()
