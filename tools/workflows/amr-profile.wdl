version 1.0

# AMR profile of one assembled pathogen isolate (A5: resistance surveillance as a
# runnable workflow).
#
# Unlike tools/workflows/ont-qc.wdl, this template runs the real tool: NCBI
# AMRFinderPlus from a digest-pinned image whose own database travels with it, so the
# run needs no network. The task reports the resistance, stress and virulence genes it
# finds and, with an organism group given, the point mutations known for that organism.
#
# What this template does NOT do:
#   - It does not fetch the DRS object. A caller stages the assembly first
#     (`ferrum pipeline forward-wes --object-id …` or any WES engine's localisation)
#     and passes the local path as `assembly_fasta`.
#   - It does not write the result back into Ferrum. `ferrum ingest` or
#     POST /api/v1/drs/objects registers `amrfinder.tsv` as a new object.
#   - It does not update `pathogen_annotations`. A finding becomes an `amrGene` filter
#     only when an operator decides to record it; Ferrum never derives annotations from
#     a workflow result on its own.
#
# State both versions in anything you publish from this: the software version and the
# database version. A finding is only as good as the database it came from. The image
# tag carries both (4.2.7 with database 2026-10-29.1).
#
# Measured on one shared x86 server with HALF a core (the cap this run had), on INSDC
# assemblies of 1.2 to 1.7 MB, 22 Dec 2026: 164 s for Salmonella Typhi and 218 s for
# Klebsiella pneumoniae with a nucleotide search, and 619 s for Vibrio cholerae, whose
# point mutations need a translated search. A whole core should roughly halve that, but
# that is an expectation, not a measurement. Nothing was measured on a Raspberry Pi.
# No run came near its 1 GB memory cap.

workflow amr_profile {
  input {
    File assembly_fasta
    # amrfinder -O takes a taxonomy group, not always the organism name: Salmonella
    # Typhi is run as "Salmonella". `amrfinder -l` lists the groups. An empty string
    # runs without point mutations.
    String organism_group = ""
    String sample_name = "isolate"
  }

  call AmrFinder {
    input:
      assembly_fasta = assembly_fasta,
      organism_group = organism_group,
      sample_name = sample_name
  }

  output {
    File amr_table = AmrFinder.amr_table
    String software_version = AmrFinder.software_version
    String database_version = AmrFinder.database_version
  }
}

task AmrFinder {
  input {
    File assembly_fasta
    String organism_group
    String sample_name
  }

  command <<<
    set -euo pipefail
    # The database is inside the image; -d is not set, and nothing is downloaded.
    # -V prints both versions; keep each one as it is reported.
    amrfinder -V > versions.txt 2>&1
    sed -n 's/^Software version: *//p' versions.txt | head -1 > software_version.txt
    sed -n 's/^Database version: *//p' versions.txt | head -1 > database_version.txt
    if [ -n "~{organism_group}" ]; then
      amrfinder -n "~{assembly_fasta}" -O "~{organism_group}" --plus --threads 1 \
        --name "~{sample_name}" -o amrfinder.tsv
    else
      amrfinder -n "~{assembly_fasta}" --plus --threads 1 \
        --name "~{sample_name}" -o amrfinder.tsv
    fi
  >>>

  output {
    File amr_table = "amrfinder.tsv"
    String software_version = read_string("software_version.txt")
    String database_version = read_string("database_version.txt")
  }

  runtime {
    # Digest-pinned: the tag names the tool version and the database version, and the
    # digest makes sure a later rebuild of that tag cannot change the findings.
    docker: "docker.io/staphb/ncbi-amrfinderplus:4.2.7-2026-10-29.1@sha256:531574b5b515a58dcd9027114802c2e652645731daf80067e7953dbdc154cbcb"
    cpu: 1
    memory: "1 GB"
  }
}
