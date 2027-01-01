# CWL v1.2.1 conformance tests through Ferrum: PASS

- Date: 2027-01-01, Ferrum tag v0.5.23 (f2470058)
- [Run on GitHub](https://github.com/SynapticFour/Ferrum/actions/runs/53115789585)
- Every single result, as `cwltest` wrote it: [single-results.tar.gz](single-results.tar.gz). `alone` and `web` are cwltool by itself, `through` and `drs` are Ferrum. Access tokens of the finished test machine are masked
- Repeat it: [the workflow](../../../../.github/workflows/cwl-conformance.yml), [the program](../../../../tools/cwl-over-wes/README.md)

## Input files as they lie on disk

| | passed | failed | not supported |
|---|---|---|---|
| cwltool alone | 377 | 1 | 0 |
| through Ferrum | 377 | 1 | 0 |

Required tests: 83, passed through Ferrum: 82

Runs through Ferrum: 378, of them 0 that Ferrum could not take or finish.

Not passed either way, required:
- required and not passed: Test for correct handling of URL-quoting in filename to refer to filename containing a hash mark

No test ended worse through Ferrum.

RESULT: PASS

## Every input file behind an address: a plain web server, and Ferrum with Crypt4GH

| | passed | failed | not supported |
|---|---|---|---|
| cwltool alone | 357 | 21 | 0 |
| through Ferrum | 362 | 16 | 0 |

Required tests: 83, passed through Ferrum: 80

Runs through Ferrum: 378, of them 0 that Ferrum could not take or finish.

Not passed either way, required:
- required and not passed: Test for correct handling of URL-quoting in filename to refer to filename containing a hash mark
- required and not passed: Test secondaryFiles on anonymous record fields
- required and not passed: Test secondaryFiles propagation through workflow

Better through Ferrum:
- failed only alone: 123 tests/dynresreq.cwl tests/dynresreq-job.yaml
- failed only alone: 130 tests/dynresreq-workflow.cwl tests/dynresreq-job.yaml
- failed only alone: 134 tests/dynresreq-dir.cwl tests/dynresreq-dir-job.yaml
- failed only alone: 178 tests/size-expression-tool.cwl tests/job-input-array-one-empty-file.json
- failed only alone: 179 tests/size-expression-tool.cwl tests/job-input-array-few-files.json
- different: Test dynamic resource reqs referencing inputs: alone ['failure'], through Ferrum ['pass']
- different: Test dynamic resource reqs referencing the size of Files inside a Directory: alone ['failure'], through Ferrum ['pass']
- different: Test simple workflow with a dynamic resource requirement: alone ['failure'], through Ferrum ['pass']
- different: Test use of size in expressions for a few files: alone ['failure'], through Ferrum ['pass']
- different: Test use of size in expressions for an empty file: alone ['failure'], through Ferrum ['pass']

No test ended worse through Ferrum.

RESULT: PASS
