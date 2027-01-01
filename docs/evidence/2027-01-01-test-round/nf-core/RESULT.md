# nf-core/viralrecon 3.0.0 through Ferrum: PASS

- Date: 2027-01-01, Ferrum tag v0.5.23 (f2470058), HELIOS 0.4.1
- [Run on GitHub](https://github.com/SynapticFour/Ferrum/actions/runs/53115791658)
- Signed record: [encrypted-samples.json](encrypted-samples.json), key [helios.pub](helios.pub). Nextflow names its 32 containers without a digest, so the record has none and says so as a failed check
- Repeat it: [the workflow](../../../../.github/workflows/nf-core.yml), [the program](../../../../tools/nf-core-over-wes/README.md)

4 sample files stored in Ferrum with Crypt4GH, named as `drs://` in the sample table. The pipeline is unchanged. Compared with Nextflow alone.

| Result | Files | Equal |
|---|---|---|
| `*.consensus.fa` | 3 | 3 |
| `variants_long_table.csv` | 1 | 1 |
| `*.pangolin.csv` | 3 | 3 |
| all files | 685 | 428 |

Different, for example because of a date, a path or a random order:

- `assembly/cutadapt/fastqc/SAMPLE1_PE.primer_trim_1_fastqc.zip`
- `assembly/cutadapt/fastqc/SAMPLE1_PE.primer_trim_2_fastqc.zip`
- `assembly/cutadapt/fastqc/SAMPLE2_PE.primer_trim_1_fastqc.zip`
- `assembly/cutadapt/fastqc/SAMPLE2_PE.primer_trim_2_fastqc.zip`
- `assembly/cutadapt/fastqc/SAMPLE3_SE.primer_trim_fastqc.zip`
- `assembly/spades/rnaviral/abacas/SAMPLE1_PE.abacas.nucmer.delta`
- `assembly/spades/rnaviral/abacas/SAMPLE1_PE.abacas.nucmer.filtered.delta`
- `assembly/spades/rnaviral/abacas/SAMPLE2_PE.abacas.nucmer.delta`
- `assembly/spades/rnaviral/abacas/SAMPLE2_PE.abacas.nucmer.filtered.delta`
- `assembly/spades/rnaviral/abacas/SAMPLE3_SE.abacas.nucmer.delta`
- `assembly/spades/rnaviral/abacas/SAMPLE3_SE.abacas.nucmer.filtered.delta`
- `assembly/spades/rnaviral/bandage/SAMPLE1_PE.png`
- `assembly/spades/rnaviral/bandage/SAMPLE1_PE.svg`
- `assembly/spades/rnaviral/bandage/SAMPLE2_PE.png`
- `assembly/spades/rnaviral/bandage/SAMPLE2_PE.svg`
- `assembly/spades/rnaviral/bandage/SAMPLE3_SE.png`
- `assembly/spades/rnaviral/bandage/SAMPLE3_SE.svg`
- `assembly/spades/rnaviral/log/SAMPLE1_PE.spades.log`
- `assembly/spades/rnaviral/log/SAMPLE2_PE.spades.log`
- `assembly/spades/rnaviral/log/SAMPLE3_SE.spades.log`
- `assembly/spades/rnaviral/quast.spades/aligned_stats/NAx_plot.pdf`
- `assembly/spades/rnaviral/quast.spades/aligned_stats/NGAx_plot.pdf`
- `assembly/spades/rnaviral/quast.spades/aligned_stats/cumulative_plot.pdf`
- `assembly/spades/rnaviral/quast.spades/basic_stats/GC_content_plot.pdf`
- `assembly/spades/rnaviral/quast.spades/basic_stats/NGx_plot.pdf`
- `assembly/spades/rnaviral/quast.spades/basic_stats/Nx_plot.pdf`
- `assembly/spades/rnaviral/quast.spades/basic_stats/SAMPLE1_PE-scaffolds_coverage_histogram.pdf`
- `assembly/spades/rnaviral/quast.spades/basic_stats/SAMPLE1_PE.scaffolds_GC_content_plot.pdf`
- `assembly/spades/rnaviral/quast.spades/basic_stats/SAMPLE2_PE-scaffolds_coverage_histogram.pdf`
- `assembly/spades/rnaviral/quast.spades/basic_stats/SAMPLE2_PE.scaffolds_GC_content_plot.pdf`
- `assembly/spades/rnaviral/quast.spades/basic_stats/SAMPLE3_SE-scaffolds_coverage_histogram.pdf`
- `assembly/spades/rnaviral/quast.spades/basic_stats/SAMPLE3_SE.scaffolds_GC_content_plot.pdf`
- `assembly/spades/rnaviral/quast.spades/basic_stats/coverage_histogram.pdf`
- `assembly/spades/rnaviral/quast.spades/basic_stats/cumulative_plot.pdf`
- `assembly/spades/rnaviral/quast.spades/contigs_reports/contigs_report_SAMPLE1_PE-scaffolds.stderr`
- `assembly/spades/rnaviral/quast.spades/contigs_reports/contigs_report_SAMPLE1_PE-scaffolds.stdout`
- `assembly/spades/rnaviral/quast.spades/contigs_reports/contigs_report_SAMPLE2_PE-scaffolds.stderr`
- `assembly/spades/rnaviral/quast.spades/contigs_reports/contigs_report_SAMPLE2_PE-scaffolds.stdout`
- `assembly/spades/rnaviral/quast.spades/contigs_reports/contigs_report_SAMPLE3_SE-scaffolds.stderr`
- `assembly/spades/rnaviral/quast.spades/contigs_reports/contigs_report_SAMPLE3_SE-scaffolds.stdout`
- and 217 more


RESULT: PASS

## Signed record

nextflow 25.10.4, Ferrum 0.5.23, nf-core/viralrecon at commit 395079f1d24dce731ac22e03d7a5e71f110103fc
32 containers, 15 files read, 691 files written, 4 inputs from DRS
