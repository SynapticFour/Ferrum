# Submission profiles (F7)

A submission package is what an archive asks for: a set of files, with the fields that
archive names, in the wording that archive uses. Ferrum builds those files from what the
catalog holds — and says first what is missing, so nobody learns it from a rejection.

Profiles are **data, not code**: one TOML file per archive under `profiles/submission/`.
Adding an archive, or following a change in one, does not need a release. Each profile
names the specification it was written from and the day that page was read.

## Use it

```bash
ferrum submission list
ferrum submission check   --profile ena-reads --records runs.json
ferrum submission package --profile ena-reads --records runs.json --output pkg.tar.gz --split
```

`check` exits 1 when the archive would refuse the submission, so a script can act on it.
`package` runs the same check first and refuses to build; `--force` builds anyway, with
the columns nobody filled in left empty. `--split` writes one package per record, for
archives whose manifest describes a single run (ENA does).

`--records` is a JSON file: one object, or an array of them. A field is read by a dotted
path, so the shape is yours; the profile says which path a column comes from.

## What a package holds

The files the profile names, and `manifest.json`: the profile id, the archive, the
specification URL with the date it was read, the number of records, and the SHA-256 of
every file in the package.

## The rule that matters

**A field nobody recorded is written empty.** Ferrum never fills one in. Until 22 December
2026 the GISAID package wrote `ONT` as the sequencing technology, `original` as the
passage, `unknown` for age, gender and clade, and `2025-01-01` as the collection date when
none was recorded — for every entry, whatever the laboratory had. A package that states a
platform nobody wrote down is worse than one that leaves the column blank: only the blank
can be noticed and filled in. A collection date Ferrum invented would be read at the
archive as the day the sample was taken.

## Writing a profile

```toml
id = "ena-reads"
archive = "ENA (Webin-CLI)"
title = "Raw reads for the European Nucleotide Archive"

[source]
url = "https://ena-docs.readthedocs.io/en/latest/submit/reads/webin-cli.html"
retrieved = "2026-12-22"
section = "Manifest file"

notes = ["Shown with the report; nothing here is checked."]

[[files]]
name = "manifest.txt"
kind = "keyvalue"        # keyvalue | table | fasta
separator = " "
one_of = [["FASTQ", "BAM", "CRAM"]]   # at least one of these must have a value

[[files.fields]]
name = "STUDY"           # the archive's own word for it
from = "submission.study"
required = true
note = "shown in the report when it is missing"

[[files.fields]]
name = "PLATFORM"
from = "experiment.platform"
required_unless = "experiment.instrument"
```

A `table` file writes one row per record, with a header line by default. A `fasta` file
needs `[files.sequence]` with `header_from` and `bases_from`. `constant` sets a value every
record shares; `allowed` lists the only values the archive takes; `warn_if_empty` asks for
a line in the report when an optional field is empty — off by default, because a report
that remarks on everything teaches a submitter to ignore it.

Ferrum ships the profiles under `profiles/submission/`. A profile file of your own works
too: pass its path instead of an id.

## What this does not do

Ferrum builds the package. It does not submit: Webin-CLI, the archive's portal or its API
does that, with the submitter's own credentials. Nothing here talks to an archive.
