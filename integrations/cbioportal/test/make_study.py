#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Writes an invented cBioPortal study and the reads behind it. No person: the reads are made up
around three well-known positions of the human genome. Needs pysam.

  make_study.py OUT [--small]     --small: made-up sequence of 30,000 bases, needs no network
"""

import json
import random
import sys
import urllib.request
from pathlib import Path

import pysam

SPAN, READ, DEPTH = 1500, 100, 1200
# gene, Entrez id, chromosome and its length in GRCh37, position, ref, alt, protein change, share in the tumour
REAL = [("BRAF", 673, "7", 159138663, 140453136, "A", "T", "p.V600E", 0.40),
        ("KRAS", 3845, "12", 133851895, 25398284, "C", "T", "p.G12D", 0.25),
        ("TP53", 7157, "17", 81195210, 7577120, "C", "T", "p.R273H", 0.60)]


def sequence(chromosome, start, end):
    """0-based start, end exclusive, GRCh37, from UCSC."""
    url = f"https://api.genome.ucsc.edu/getData/sequence?genome=hg19;chrom=chr{chromosome};start={start};end={end}"
    with urllib.request.urlopen(url, timeout=60) as r:
        return json.load(r)["dna"].upper()


def write_bam(path, loci, share_of):
    header = {"HD": {"VN": "1.6", "SO": "coordinate"}, "SQ": [{"SN": x[2], "LN": x[3]} for x in loci]}
    with pysam.AlignmentFile(str(path), "wb", header=header) as out:
        for index, (gene, _, _, _, position, ref, alt, _, share, start, dna) in enumerate(loci):
            at = position - 1 - start
            assert dna[at] == ref, f"{gene}: the reference has {dna[at]}, not {ref}"
            for n, begin in enumerate(sorted(random.randrange(max(0, at - SPAN), min(at + SPAN, len(dna) - READ)) for _ in range(DEPTH))):
                bases = list(dna[begin:begin + READ])
                if begin <= at < begin + READ and random.random() < share_of(share):
                    bases[at - begin] = alt
                read = pysam.AlignedSegment()
                read.query_name = f"{gene}-{n}"
                read.query_sequence = "".join(bases)
                read.flag = 16 * (n % 2)
                read.reference_id, read.reference_start = index, start + begin
                read.mapping_quality, read.cigar = 60, [(0, READ)]
                read.query_qualities = pysam.qualitystring_to_array("I" * READ)
                out.write(read)
    pysam.index(str(path))


def main():
    out, small = Path(sys.argv[1]), "--small" in sys.argv
    random.seed(7)
    study = out / "study"
    (study / "case_lists").mkdir(parents=True, exist_ok=True)
    loci = []
    if small:
        for x in REAL:
            dna = "".join(random.choice("ACGT") for _ in range(30000))
            loci.append((*x[:3], 30000, 10029, x[5], x[6], x[7], x[8], 0, dna[:10028] + x[5] + dna[10029:]))
        (out / "ref.fa").write_text("".join(f">{x[2]}\n{x[10]}\n" for x in loci))
        pysam.faidx(str(out / "ref.fa"))
    else:
        for x in REAL:
            start = x[4] - 1 - SPAN
            loci.append((*x, start, sequence(x[2], start, x[4] + SPAN)))
    write_bam(out / "P1-T.bam", loci, lambda share: share)
    write_bam(out / "P1-N.bam", loci, lambda share: 0)

    name = "reads_demo"
    files = {
        "meta_study.txt": f"type_of_cancer: mixed\ncancer_study_identifier: {name}\nname: Invented study with reads\n"
                          "description: Invented patients. The reads behind the variants are in Ferrum.\nadd_global_case_list: true\nreference_genome: hg19\n",
        "meta_clinical_sample.txt": f"cancer_study_identifier: {name}\ngenetic_alteration_type: CLINICAL\ndatatype: SAMPLE_ATTRIBUTES\ndata_filename: data_clinical_sample.txt\n",
        "data_clinical_sample.txt": "#Patient Identifier\tSample Identifier\tCancer Type\n#Patient\tSample\tCancer Type\n#STRING\tSTRING\tSTRING\n#1\t1\t1\n"
                                    "PATIENT_ID\tSAMPLE_ID\tCANCER_TYPE\nP1\tP1-T\tMixed\nP2\tP2-T\tMixed\n",
        "meta_mutations.txt": f"cancer_study_identifier: {name}\ngenetic_alteration_type: MUTATION_EXTENDED\ndatatype: MAF\nstable_id: mutations\n"
                              "show_profile_in_analysis_tab: true\nprofile_name: Mutations\nprofile_description: Invented mutations\ndata_filename: data_mutations.txt\n",
        "case_lists/cases_sequenced.txt": f"cancer_study_identifier: {name}\nstable_id: {name}_sequenced\ncase_list_name: Samples with mutation data\n"
                                          "case_list_description: All samples\ncase_list_ids: P1-T\tP2-T\n",
    }
    maf = ["Hugo_Symbol\tEntrez_Gene_Id\tNCBI_Build\tChromosome\tStart_Position\tEnd_Position\tVariant_Classification\tVariant_Type\t"
           "Reference_Allele\tTumor_Seq_Allele1\tTumor_Seq_Allele2\tTumor_Sample_Barcode\tHGVSp_Short\tt_alt_count\tt_ref_count"]
    for sample, chosen in (("P1-T", loci), ("P2-T", loci[1:2])):
        for gene, entrez, chromosome, _, position, ref, alt, protein, share, *_ in chosen:
            maf.append(f"{gene}\t{entrez}\tGRCh37\t{chromosome}\t{position}\t{position}\tMissense_Mutation\tSNP\t{ref}\t{ref}\t{alt}\t{sample}\t"
                       f"{protein}\t{round(40 * share)}\t{round(40 * (1 - share))}")
    files["data_mutations.txt"] = "\n".join(maf) + "\n"
    for path, text in files.items():
        (study / path).write_text(text)
    print("study and reads written to", out)


main()
