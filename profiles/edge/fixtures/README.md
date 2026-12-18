# Edge profile fixtures

Small files for the `edge` profile proof (`deploy/scripts/ci-profile.sh edge`). The script uploads them through `POST /api/v1/drs/ingest/file`; HelixTest `--profile edge` then reads them through DRS, Beacon and htsget.

| File | Content |
|------|---------|
| `edge-reads.bam`, `.bai` | 24 synthetic 50 bp reads on `chr1` (length 5000), positions 50–2000. |
| `edge-variants.vcf.gz`, `.tbi` | Three SNVs on `chr1`: 300 G>C, **1000 A>T**, 1500 C>G (bgzip, tabix). |

HelixTest asks Beacon for `1:1000 A>T` and htsget for regions on `chr1`, so both files use `chr1`. The data are random and describe no person. They were written with pysam 0.24 (`pysam.AlignmentFile`, `pysam.index`, `pysam.tabix_index`).
