# Test round at the turn of the year 2026/27

What ran through Ferrum, what came out, and the signed records of it. In short words, with limits:
[synapticfour.com/en/ferrum/tests](https://synapticfour.com/en/ferrum/tests/).

These are our own tests of our own software. Theiagen, nf-core and the CWL project took no part.

| Test | Result | Ferrum | Files |
|---|---|---|---|
| Four Theiagen workflows, unchanged, inputs as files, from DRS, from DRS with Crypt4GH. Twice | expected findings in 24 of 24 runs | v0.5.22 | [theiagen](theiagen/) |
| Every way of storing data, registered data at size, failures, WDL over TES. Twice | 20 of 20 runs, 4 of 4, 88 of 88, 8 of 8 | v0.5.22 | [storage-and-failures](storage-and-failures/) |
| The official CWL v1.2.1 tests | 377 of 378, the same as cwltool alone | v0.5.23 | [cwl](cwl/RESULT.md) |
| nf-core/viralrecon 3.0.0, small test data, samples stored with Crypt4GH | consensus, variant table and lineages byte for byte as with Nextflow alone | v0.5.23 | [nf-core](nf-core/RESULT.md) |

## Check the signed records

```bash
pip install helios-audit
./tools/check-records.sh      # from the root of this repository
```

There are 45 records (`*.json`), each next to the public key it was signed with (`helios.pub`). HELIOS
wrote them (0.3.0, and 0.4.1 for nf-core) from the finished runs, without a command for each run. Change one character in a
record and the check fails.

- A valid signature shows that the record was not changed after signing. It does not show that the
  analysis is right.
- The keys were made for these tests and their private halves deleted afterwards. That a key is ours,
  you only know because it lies in this repository.
- The time in a record comes from the machine itself.
- The paths in the records are those of a rented server that no longer exists. Input and result files
  are not here, only their checksums. The samples are public, so the input checksums can be compared.

## Repeat it

CWL and nf-core run on GitHub with one click, without cost:
[cwl-conformance.yml](../../../.github/workflows/cwl-conformance.yml),
[nf-core.yml](../../../.github/workflows/nf-core.yml).

The Theiagen and storage tests need a Linux x86_64 computer with Docker, 8 processors, 32 GB of memory
and 60 GB of free disk, more for `--proof`. [`scripts/workflow-check`](scripts/workflow-check) is the program that ran here.
For publishing, only its help text, its folder names and the list command were changed.

```bash
cd docs/evidence/2027-01-01-test-round
./scripts/workflow-check check workflows/theiacov-fasta.toml            # is the computer suitable?
./scripts/workflow-check fetch workflows/theiacov-fasta.toml --billing-project MY-GOOGLE-PROJECT
./scripts/workflow-check run workflows/theiacov-fasta.toml --ferrum-src ../../.. --drs --helios
./scripts/workflow-check run workflows/theiacov-fasta.toml --ferrum-src ../../.. --proof abcd --helios
```

Theiagen keeps its reference files in a Google bucket where the reader pays for the download, so `fetch`
needs a Google project. The samples themselves come from NCBI and ENA.

## Limits

- One sample for each workflow. That shows it works. It is no validation.
- One type of server. A power cut, a full network failure and large human genomes were not tested.
- `TheiaCoV_Illumina_PE` needed one extra input and one miniwdl setting, for reasons in the workflow and
  in miniwdl. They are in [the file](workflows/theiacov-illumina-pe.toml).
- Some result files differ from run to run, for example because they contain a date or a path. Each report
  names them.
