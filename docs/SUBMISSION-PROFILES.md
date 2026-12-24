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

## Experimental profiles

A profile may carry `status = "experimental"`. That says it was written from a standard the
archive builds on, not from the archive's own template, and the difference is real: the
template is what the archive validates against. `ferrum submission list` marks it, the
check report names it, and `manifest.json` carries it into the package.

`africa-cdc-klebsiella` is one. Africa CDC's continental platform is AGARI (African Genomic
Archive for Response and Insight), run with ASLM, which validates each submission against
its own pathogen-specific spreadsheet; those templates come out of the Africa CDC / ASLM /
PHA4GE collaboration. The spreadsheet is the authority and is not a machine-readable
specification, so this profile follows the published Klebsiella genome metadata standard
the same collaboration builds on — a close relative of AGARI's Klebsiella template, not a
copy. Download the template from the AGARI site, compare the columns, and change the TOML
where they differ. That is why a profile is one file.

`ena-sample` is the other. It writes the XML that registers an isolate as a sample, which
is the step that has to happen *before* `ena-reads`: that profile's own notes say STUDY and
SAMPLE must already exist at ENA, and until this one a lab following Ferrum had the manifest
for step two and nothing for step one. The document's shape comes from ENA's page for
registering samples programmatically. What it carries deliberately is the shape and the
three parts that page documents: the submitter's alias, the taxon id at species level, and
the checklist as a tag/value pair. What it does not carry is the mandatory field list of a
particular checklist -- those live with the checklist, differ per checklist, and inventing
them would be worse than leaving them out. The profile's notes say where to get them, and
each is one more `[[files.fields]]` entry.

It is marked experimental for a narrower reason than `africa-cdc-klebsiella`: the shape is
from ENA's own documentation, but a submission is validated against a checklist this
profile does not ship, so a package that passes `ferrum submission check` can still be
refused for a field the checklist wants.

Two details in that file are the reason it exists. ENA fills the scientific name in from
the taxon id, so the profile writes none -- a wrong name beside a right id is a
contradiction the archive has to resolve. And `ENA-CHECKLIST` is a tag/value pair inside
`SAMPLE_ATTRIBUTES`, not an attribute of the `SAMPLE` element: written as an attribute it
parses in every XML tool and is refused at the archive, which is the kind of afternoon this
profile saves. Both are held by tests.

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
record shares; `allowed` lists the only values the archive takes; `required_if = { from =
"host.infection", equals = "Infection" }` reads a standard's "required if" straight across;
`warn_if_empty` asks for a line in the report when an optional field is empty — off by default, because a report
that remarks on everything teaches a submitter to ignore it.

Ferrum ships the profiles under `profiles/submission/`. A profile file of your own works
too: pass its path instead of an id.

## What this does not do

Ferrum builds the package. It does not submit: Webin-CLI, the archive's portal or its API
does that, with the submitter's own credentials. Nothing here talks to an archive.
