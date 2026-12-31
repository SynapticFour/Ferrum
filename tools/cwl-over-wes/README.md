# CWL conformance tests through Ferrum

`ferrum-cwl-runner` takes the same arguments as `cwltool` and lets Ferrum's WES run the workflow. So
the [official CWL conformance tests](https://github.com/common-workflow-language/cwl-v1.2) can be
run through Ferrum with their own tool, `cwltest`.

Ferrum does not interpret CWL. It starts cwltool. What the tests can show is that Ferrum passes
workflows, inputs and results on without changing them. So they run twice: with cwltool alone, and
through Ferrum. `compare.py` compares test by test.

```bash
export FERRUM_URL=http://127.0.0.1:8080
T="cwltest --test conformance_tests.yaml -j 4"
$T --tool cwltool --junit-xml alone.xml > alone.txt 2>&1
FERRUM_CWL_LOG=runs.log $T --tool ferrum-cwl-runner --junit-xml through.xml > through.txt 2>&1
compare.py conformance_tests.yaml alone through runs.log
```

With `FERRUM_CWL_DRS=1` every input file is stored in Ferrum first, encrypted, and the workflow gets
`drs://` in its place. cwltool then reads its inputs from an address, and there it can do less than
with files on disk: it does not find companion files by itself (`ref.fasta.fai` beside `ref.fasta`)
and cannot read a file's content into an expression (`loadContents`). That is so without Ferrum too.
`FERRUM_CWL_HTTP` measures it: cwltool alone, with every input from a plain web server. Ferrum has to
be at least as good.

Ferrum has to run on the same machine, with `FERRUM_WES_EXECUTOR=local`, because the results are read
in the run's folder.

[The workflow](../../.github/workflows/cwl-conformance.yml) runs both ways on GitHub. The result
allows one sentence: Ferrum passes the same CWL v1.2 tests as the cwltool version it starts. It is no
certificate.
