# nf-core pipelines through Ferrum

`compare-run.py` runs one Nextflow pipeline twice, unchanged: by itself with the sample files from
their addresses, and through Ferrum's WES. For the second run every sample file is stored in Ferrum
first, encrypted with Crypt4GH, and the sample table names `drs://` where the file names stood.

It passes if the run through Ferrum completes, writes files of the same names, the results named with
`--same` are equal byte by byte, and Ferrum's origin graph names every sample file.

[The workflow](../../.github/workflows/nf-core.yml) does this on GitHub with nf-core/viralrecon and its
own small test data, seals the run with HELIOS and checks the signature. The key is made for that one
job. Small test data shows that the pieces fit together. It says nothing about speed or about large
data.
