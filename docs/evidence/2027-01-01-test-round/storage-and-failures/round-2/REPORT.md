# Ferrum, all ways of storing data and failures: PASS

- Date: 2026-12-31T185436Z
- Ferrum: commit b1ab0e9ac98d105becd4a15617e4eb5b07a9906d, sha256 of the gateway 26dba003930199b9
- Workflow in part A: https://github.com/theiagen/public_health_bioinformatics.git v5.0.0, commit b6414ab527884205c5260f92b0c34fd37f50345d, `workflows/theiacov/wf_theiacov_fasta.wdl`
- Engine: miniwdl v1.16.0
- Machine: Linux x86_64, 8 CPU, 31 GB
- Parts run: A, B, C, D

S3 server: `chrislusf/seaweedfs:3.80`. Each storage has its own Ferrum, database and key.

## Part A, 20 runs: PASS

| Storage | Input | State | Expected values | HELIOS | Minutes |
|---|---|---|---|---|---|
| local disk | file | `COMPLETE` | ok | — | 2.1 |
| local disk | file | `COMPLETE` | ok | 9 checks ok | 0.8 |
| local disk | registered only | `COMPLETE` | ok | — | 1.0 |
| local disk | registered only | `COMPLETE` | ok | 10 checks ok | 0.8 |
| local disk | plaintext | `COMPLETE` | ok | — | 0.8 |
| local disk | plaintext | `COMPLETE` | ok | 10 checks ok | 0.9 |
| local disk | Crypt4GH | `COMPLETE` | ok | — | 0.8 |
| local disk | Crypt4GH | `COMPLETE` | ok | 10 checks ok | 0.8 |
| S3 | file | `COMPLETE` | ok | — | 0.8 |
| S3 | file | `COMPLETE` | ok | 9 checks ok | 0.8 |
| S3 | registered only | `COMPLETE` | ok | — | 0.8 |
| S3 | registered only | `COMPLETE` | ok | 10 checks ok | 0.8 |
| S3 | plaintext | `COMPLETE` | ok | — | 1.2 |
| S3 | plaintext | `COMPLETE` | ok | 10 checks ok | 0.8 |
| S3 | Crypt4GH | `COMPLETE` | ok | — | 0.8 |
| S3 | Crypt4GH | `COMPLETE` | ok | 10 checks ok | 0.8 |
| local disk with hard links | registered only | `COMPLETE` | ok | — | 0.7 |
| local disk with hard links | registered only | `COMPLETE` | ok | 10 checks ok | 0.7 |
| local disk with hard links | plaintext | `COMPLETE` | ok | — | 0.8 |
| local disk with hard links | plaintext | `COMPLETE` | ok | 10 checks ok | 0.9 |

37 reported values, compared between 20 finished runs: all the same.

## Part C, failures: PASS (88 of 88)

| Case | Has to happen | Happened | |
|---|---|---|---|
| local disk: nothing wrong, registered only | right result, so that the errors below mean something | `COMPLETE`, hash right | ok |
| local disk: the registered file after the run | unchanged | unchanged | ok |
| local disk: nothing wrong, plaintext | right result, so that the errors below mean something | `COMPLETE`, hash right | ok |
| local disk: nothing wrong, Crypt4GH | right result, so that the errors below mean something | `COMPLETE`, hash right | ok |
| local disk: two files with the same name in one workflow | each input is its own file | `COMPLETE` | ok |
| local disk: one bit of the Crypt4GH file changed, read | an error, or a transfer that breaks off | status 200, transfer broken (curl 18) | ok |
| local disk: one bit of the Crypt4GH file changed, workflow | ends with an error, no result | `EXECUTOR_ERROR`. DownloadFailed unable to download http://172.17.0.1:57685/api/v1/drs/objects/01MB6RENAYQ4CT5QNG6TM4NEKC/stream/sample.txt?input_token=… | ok |
| local disk: registered file deleted, read | an error, or a transfer that breaks off | status 404 | ok |
| local disk: registered file deleted, workflow | ends with an error, no result | `refused with status 400`. {"msg": "validation: workflow input could not be resolved -- drs://172.17.0.1:57685/01MB6RESGETMY9Y59W5XVSXQ00: 01MB6RESGETMY9Y59W5XVSXQ00: storage object missi | ok |
| local disk: registered file is longer, read | an error, or a transfer that breaks off | status 409 | ok |
| local disk: registered file is longer, workflow | ends with an error, no result | `refused with status 400`. {"msg": "validation: workflow input could not be resolved -- drs://172.17.0.1:57685/01MB6RESMF8W2Z0JZVVW42Q1M5: stored object does not match the catalogue: 01MB | ok |
| local disk: registered file is longer, checksum given, read | an error, or a transfer that breaks off | status 409 | ok |
| local disk: registered file is longer, checksum given, workflow | ends with an error, no result | `refused with status 400`. {"msg": "validation: workflow input could not be resolved -- drs://172.17.0.1:57685/01MB6RESS92GD18QWZ6WQ3CV1S: stored object does not match the catalogue: 01MB | ok |
| local disk: registered file is shorter, read | an error, or a transfer that breaks off | status 409 | ok |
| local disk: registered file is shorter, workflow | ends with an error, no result | `refused with status 400`. {"msg": "validation: workflow input could not be resolved -- drs://172.17.0.1:57685/01MB6RESXAGPVHDS2MHWA9RKZ0: stored object does not match the catalogue: 01MB | ok |
| local disk: registered file is shorter, checksum given, read | an error, or a transfer that breaks off | status 409 | ok |
| local disk: registered file is shorter, checksum given, workflow | ends with an error, no result | `refused with status 400`. {"msg": "validation: workflow input could not be resolved -- drs://172.17.0.1:57685/01MB6RET2307BY2SQC2PVVH174: stored object does not match the catalogue: 01MB | ok |
| local disk: registered file has other content, same length, read | an error, or a transfer that breaks off | status 409 | ok |
| local disk: registered file has other content, same length, workflow | ends with an error, no result | `refused with status 400`. {"msg": "validation: workflow input could not be resolved -- drs://172.17.0.1:57685/01MB6RET6RFB07C5JY32S55NSK: stored object 01MB6RET6RFB07C5JY32S55NSK was wri | ok |
| local disk: registered file has other content, same length, checksum given, read | an error, or a transfer that breaks off | status 409 | ok |
| local disk: registered file has other content, same length, checksum given, workflow | ends with an error, no result | `refused with status 400`. {"msg": "validation: workflow input could not be resolved -- drs://172.17.0.1:57685/01MB6RETB6EWARMMVWSKGP58QS: stored object 01MB6RETB6EWARMMVWSKGP58QS was wri | ok |
| S3: nothing wrong, registered only | right result, so that the errors below mean something | `COMPLETE`, hash right | ok |
| S3: the registered file after the run | unchanged | unchanged | ok |
| S3: nothing wrong, plaintext | right result, so that the errors below mean something | `COMPLETE`, hash right | ok |
| S3: nothing wrong, Crypt4GH | right result, so that the errors below mean something | `COMPLETE`, hash right | ok |
| S3: two files with the same name in one workflow | each input is its own file | `COMPLETE` | ok |
| S3: one bit of the Crypt4GH file changed, read | an error, or a transfer that breaks off | status 200, transfer broken (curl 18) | ok |
| S3: one bit of the Crypt4GH file changed, workflow | ends with an error, no result | `EXECUTOR_ERROR`. DownloadFailed unable to download http://172.17.0.1:54069/api/v1/drs/objects/01MB6RFK3V51JR4RQ2AWQH28JD/stream/sample.txt?input_token=… | ok |
| S3: registered file deleted, read | an error, or a transfer that breaks off | status 404 | ok |
| S3: registered file deleted, workflow | ends with an error, no result | `refused with status 400`. {"msg": "validation: workflow input could not be resolved -- drs://172.17.0.1:54069/01MB6RFQE22T0T7Z0X7KJ20C6P: 01MB6RFQE22T0T7Z0X7KJ20C6P: storage object missi | ok |
| S3: registered file is longer, read | an error, or a transfer that breaks off | status 409 | ok |
| S3: registered file is longer, workflow | ends with an error, no result | `refused with status 400`. {"msg": "validation: workflow input could not be resolved -- drs://172.17.0.1:54069/01MB6RFQN0FYM0RT34ZD53N7BW: stored object does not match the catalogue: 01MB | ok |
| S3: registered file is longer, checksum given, read | an error, or a transfer that breaks off | status 409 | ok |
| S3: registered file is longer, checksum given, workflow | ends with an error, no result | `refused with status 400`. {"msg": "validation: workflow input could not be resolved -- drs://172.17.0.1:54069/01MB6RFQVMJCDDGQZWD3590ZA8: stored object does not match the catalogue: 01MB | ok |
| S3: registered file is shorter, read | an error, or a transfer that breaks off | status 409 | ok |
| S3: registered file is shorter, workflow | ends with an error, no result | `refused with status 400`. {"msg": "validation: workflow input could not be resolved -- drs://172.17.0.1:54069/01MB6RFR169CEHEZ2YHTXMN18R: stored object does not match the catalogue: 01MB | ok |
| S3: registered file is shorter, checksum given, read | an error, or a transfer that breaks off | status 409 | ok |
| S3: registered file is shorter, checksum given, workflow | ends with an error, no result | `refused with status 400`. {"msg": "validation: workflow input could not be resolved -- drs://172.17.0.1:54069/01MB6RFR7XKTA3EDF7FAHSCC6K: stored object does not match the catalogue: 01MB | ok |
| S3: registered file has other content, same length, read | an error, or a transfer that breaks off | status 409 | ok |
| S3: registered file has other content, same length, workflow | ends with an error, no result | `refused with status 400`. {"msg": "validation: workflow input could not be resolved -- drs://172.17.0.1:54069/01MB6RFREE7AX690K8TJZ933RB: stored object 01MB6RFREE7AX690K8TJZ933RB was wri | ok |
| S3: registered file has other content, same length, checksum given, read | an error, or a transfer that breaks off | status 409 | ok |
| S3: registered file has other content, same length, checksum given, workflow | ends with an error, no result | `refused with status 400`. {"msg": "validation: workflow input could not be resolved -- drs://172.17.0.1:54069/01MB6RFRN9639CCAMMKR7RNZ6A: stored object 01MB6RFRN9639CCAMMKR7RNZ6A was wri | ok |
| local disk with hard links: nothing wrong, registered only | right result, so that the errors below mean something | `COMPLETE`, hash right | ok |
| local disk with hard links: the registered file after the run | unchanged | unchanged | ok |
| local disk with hard links: nothing wrong, plaintext | right result, so that the errors below mean something | `COMPLETE`, hash right | ok |
| local disk with hard links: nothing wrong, Crypt4GH | right result, so that the errors below mean something | `COMPLETE`, hash right | ok |
| local disk with hard links: two files with the same name in one workflow | each input is its own file | `COMPLETE` | ok |
| local disk with hard links: one bit of the Crypt4GH file changed, read | an error, or a transfer that breaks off | status 200, transfer broken (curl 18) | ok |
| local disk with hard links: one bit of the Crypt4GH file changed, workflow | ends with an error, no result | `EXECUTOR_ERROR`. DownloadFailed unable to download http://172.17.0.1:43129/api/v1/drs/objects/01MB6RGBSVBBTT8JPZ3GRVMYZP/stream/sample.txt?input_token=… | ok |
| local disk with hard links: registered file deleted, read | an error, or a transfer that breaks off | status 404 | ok |
| local disk with hard links: registered file deleted, workflow | ends with an error, no result | `refused with status 400`. {"msg": "validation: workflow input could not be resolved -- drs://172.17.0.1:43129/01MB6RGFZECC18W9HFPC08X4ZA: 01MB6RGFZECC18W9HFPC08X4ZA: storage object missi | ok |
| local disk with hard links: registered file is longer, read | an error, or a transfer that breaks off | status 409 | ok |
| local disk with hard links: registered file is longer, workflow | ends with an error, no result | `refused with status 400`. {"msg": "validation: workflow input could not be resolved -- drs://172.17.0.1:43129/01MB6RGG4DA7JDG4YFBVP77D8W: stored object does not match the catalogue: 01MB | ok |
| local disk with hard links: registered file is longer, checksum given, read | an error, or a transfer that breaks off | status 409 | ok |
| local disk with hard links: registered file is longer, checksum given, workflow | ends with an error, no result | `refused with status 400`. {"msg": "validation: workflow input could not be resolved -- drs://172.17.0.1:43129/01MB6RGG98N0XQRNQ7T185PKWG: stored object does not match the catalogue: 01MB | ok |
| local disk with hard links: registered file is shorter, read | an error, or a transfer that breaks off | status 409 | ok |
| local disk with hard links: registered file is shorter, workflow | ends with an error, no result | `refused with status 400`. {"msg": "validation: workflow input could not be resolved -- drs://172.17.0.1:43129/01MB6RGGEQ2QTEWCCW03KXNQ7V: stored object does not match the catalogue: 01MB | ok |
| local disk with hard links: registered file is shorter, checksum given, read | an error, or a transfer that breaks off | status 409 | ok |
| local disk with hard links: registered file is shorter, checksum given, workflow | ends with an error, no result | `refused with status 400`. {"msg": "validation: workflow input could not be resolved -- drs://172.17.0.1:43129/01MB6RGGKPM33F34XK1683ZQJN: stored object does not match the catalogue: 01MB | ok |
| local disk with hard links: registered file has other content, same length, read | an error, or a transfer that breaks off | status 409 | ok |
| local disk with hard links: registered file has other content, same length, workflow | ends with an error, no result | `refused with status 400`. {"msg": "validation: workflow input could not be resolved -- drs://172.17.0.1:43129/01MB6RGGRHQSHCKKGXN9W02XNZ: stored object 01MB6RGGRHQSHCKKGXN9W02XNZ was wri | ok |
| local disk with hard links: registered file has other content, same length, checksum given, read | an error, or a transfer that breaks off | status 409 | ok |
| local disk with hard links: registered file has other content, same length, checksum given, workflow | ends with an error, no result | `refused with status 400`. {"msg": "validation: workflow input could not be resolved -- drs://172.17.0.1:43129/01MB6RGGXXZJTSD9SRFG21H9WJ: stored object 01MB6RGGXXZJTSD9SRFG21H9WJ was wri | ok |
| local disk: key exchanged after storing, read | an error, or a transfer that breaks off | status 200, transfer broken (curl 18) | ok |
| local disk: key exchanged after storing, workflow | ends with an error, no result | `EXECUTOR_ERROR`. DownloadFailed unable to download http://172.17.0.1:57685/api/v1/drs/objects/01MB6RGH38GZFXKZPR5NF746X7/stream/sample.txt?input_token=… | ok |
| local disk: the right key is back | the file can be read again | status 200 | ok |
| S3: key exchanged after storing, read | an error, or a transfer that breaks off | status 200, transfer broken (curl 18) | ok |
| S3: key exchanged after storing, workflow | ends with an error, no result | `EXECUTOR_ERROR`. DownloadFailed unable to download http://172.17.0.1:54069/api/v1/drs/objects/01MB6RGQGJB1K0MK1SYS52QR73/stream/sample.txt?input_token=… | ok |
| S3: the right key is back | the file can be read again | status 200 | ok |
| local disk with hard links: key exchanged after storing, read | an error, or a transfer that breaks off | status 200, transfer broken (curl 18) | ok |
| local disk with hard links: key exchanged after storing, workflow | ends with an error, no result | `EXECUTOR_ERROR`. DownloadFailed unable to download http://172.17.0.1:43129/api/v1/drs/objects/01MB6RGXY0SZ99NM0WJK4BTP15/stream/sample.txt?input_token=… | ok |
| local disk with hard links: the right key is back | the file can be read again | status 200 | ok |
| valid link | opens the file | status 200 | ok |
| expired link | status 403 | status 403 | ok |
| link of another file | status 403 | status 403 | ok |
| link signed with another secret | status 403 | status 403 | ok |
| Ferrum killed, the engine lives on, then started again | within 3 minutes an error or the right result | `COMPLETE`, engine process known, result file is there | ok |
| the same run once more | right result | `COMPLETE` | ok |
| Ferrum and the engine killed, then started again | within 3 minutes an error | `SYSTEM_ERROR`, engine process known | ok |
| the same run once more | right result | `COMPLETE` | ok |
| signed in, open file, read | opens | status 200 | ok |
| signed in, open file, workflow | accepted | status 200 | ok |
| not signed in, open file, read | status 401 or 403 | status 401 | ok |
| not signed in, open file, workflow | refused with 401 or 403 | status 401 {"msg": "unauthorized: Bearer authentication required when require_auth is enabled", "status_code": | ok |
| signed in, file of a closed study, read | status 401 or 403 | status 403 | ok |
| signed in, file of a closed study, workflow | refused with 401 or 403 | status 403 {"msg": "forbidden: workflow input could not be resolved -- drs://172.17.0.1:48781/01MB6RK6JWREBCSV0 | ok |
| not signed in, file of a closed study, read | status 401 or 403 | status 401 | ok |
| not signed in, file of a closed study, workflow | refused with 401 or 403 | status 401 {"msg": "unauthorized: Bearer authentication required when require_auth is enabled", "status_code": | ok |

The workflow here is one small step that reads its input completely. An expired link was tested on the link itself; a workflow that waits longer than 6 hours was not run. This build has no rules for closed studies, so it refuses them to everybody. That a person with the right permission gets in is therefore not shown.

## Part B, registered data at size: PASS (4 of 4)

| Case | Has to happen | Happened | |
|---|---|---|---|
| One file of 100 GB (sparse, only the last MiB has content) | registered in under 1 s, no copy, its last MiB comes back right | 0.05 s, Ferrum's folder grew by 0.0 MB, last MiB right | ok |
| 1,000,000 files of 1 kB | all registered, 1000 random ones come back right | 1,000,000 in 1.0 min (16,695 per second, 8 requests at a time), database grew by 1,621 MB, Ferrum's folder by 0.0 MB; 1000 of 1000 right, 46.1 ms each | ok |
| Workflow on a registered file of 20 GB, through its URL | right result. The copied bytes are only recorded | `COMPLETE` after 4.3 min, hash right, 20.00 GB copied for this run, 83 CPU s of Ferrum | ok |
| Workflow on a registered file of 20 GB, as a hard link | right result, nothing copied | `COMPLETE` after 1.6 min, hash right, 0.00 GB copied for this run, 1 CPU s of Ferrum | ok |

## Part D: WDL over TES: PASS (8 of 8)

| Case | Has to happen | Happened | |
|---|---|---|---|
| What Ferrum promises when its TES answers | WDL is in the list | CWL, Nextflow, Snakemake, WDL | ok |
| A WDL with the Cromwell image that Ferrum names itself | COMPLETE | COMPLETE | ok |
| A WDL without input files | COMPLETE, and the container's own answer in the result | COMPLETE | ok |
| A WDL with a file from DRS, plaintext | COMPLETE, and the workflow saw the original bytes | COMPLETE, right hash | ok |
| A WDL with a file from DRS, Crypt4GH | COMPLETE, and the workflow saw the original bytes | COMPLETE, right hash | ok |
| A step that fails | an error state, no result | EXECUTOR_ERROR | ok |
| The engine's image is not on the list of allowed images: the run | refused or an error, never COMPLETE | refused with status 400 | ok |
| The same node: what Ferrum promises | WDL is not in the list | nothing | ok |

All other cases use `broadinstitute/cromwell:91`.

Ferrum starts one container with Cromwell, and Cromwell starts the steps beside it. That needs the Docker socket inside the Cromwell container, which gives a workflow full control of the machine. Not for a public node.
