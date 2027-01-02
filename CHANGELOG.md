## [Unreleased]

### Security

- **A registered address is looked up before a workflow gets it.** Ferrum checked the text of the
  address only, so a name that leads into the node's network was handed to the engine. A name
  that this node cannot look up still passes, because behind a proxy only the proxy may know it.
- **The Ansible playbook for Postgres has no default password.** Without `vault_ferrum_db_password`
  it set `ferrum`. Now it stops. If you installed with it, change the password.

### Fixed

- **A person from a trusted second broker is not refused for having no visas in the token.** Ferrum
  asked its own broker for them, which does not know the token and said no. It asks the broker that
  made the token now, and only brokers named in the configuration.

## [0.5.27] - 2027-01-02

### Fixed

Found by following the operator guides on empty machines, which CI now does
(`customer-guides.yml`, job "Operator guide").

- **A list setting works as an environment variable.** `FERRUM_AUTH__TRUSTED_ISSUERS`, by which a
  node accepts the brokers of other nodes, stopped the start with "expected a sequence", filled
  in or empty. So did every other list, except two. They all take one text with commas now.
- **The lean node starts, and it verifies visas.** Its example file set that variable to an empty
  text, and Caddy waited for a health check that the image, which holds no shell, could not answer.
  It also named the `-edge` image, which refuses every visa because it is built without the part
  that verifies them; it is `-edge-infra` now. In `.env` the setting is called
  `FERRUM_AUTH__TRUSTED_ISSUERS`, as everywhere else.
- `check-ads.sh` refused every `ads.toml` that was filled in as asked, because the comments of the
  example name the same placeholder addresses. Four lines are to be filled in, not two.
- `make down-eval` stops the stack of `make eval`. It asked for a secret that only `make eval` knew.
- **The offline bundle installs on a machine without a network.** Its Compose file named the
  images of Postgres, SeaweedFS, Keycloak and nginx by a digest that an imported image no longer
  has, so nothing started. `import.sh` looked for a folder that the bundle does not contain, and
  `install.sh` was not executable. The bundles of earlier versions do not install offline; use one
  from this version on.

### Changed

- ga4gh-infra v0.2.20: its native installation starts, with secrets of its own, and the agreement
  registry takes profiles only with a key.

## [0.5.26] - 2027-01-01

Found by following the guides as a new user on an empty account.

### Added

- `ferrum --version`.
- `install.sh` compares the download with `SHA256SUMS.txt` of the release and installs nothing if it
  differs. It no longer uses a fixed file name in `/tmp`, and all its messages are in English.

### Fixed

- `database.url` with an SQLite file (`FERRUM_DATABASE__URL=sqlite:/data/ferrum.db`) opens that file.
  Ferrum recognised the address as SQLite and then opened `database.sqlite_path`, by default
  `ferrum.db` in its working directory: in a container the database was gone with the container. If
  the new file does not exist and the old one does, Ferrum says so at the start.
- The small Docker demo of `install.sh` showed an error page at port 8082 instead of the web
  interface, lost all files when it was stopped, and answered the whole network without a sign-in. It
  now shows the interface, keeps its files and answers on this computer only.
- `install.sh` no longer asks the GitHub API for the newest version. That API allows 60 requests an hour
  for everybody behind one address, and then the installation failed.
- `ferrum demo status` and `ferrum demo stop` work for a demo without Docker. They asked Docker and
  failed. A second start says that the demo is already running.
- The installation guide says how to remove what `install.sh` installed, and names the object store
  that the demo really contains (SeaweedFS).

## [0.5.25] - 2027-01-01

### Security

Found on 2027-01-01 while looking at every address that Ferrum calls. All of it was in v0.5.24 and
earlier. CI now asks a running node with a server inside its network
(`deploy/scripts/ci-access-check.py`).

- **On nodes with an access service or a service registry, everyone could have Ferrum call any
  address and read the answer, also without signing in.** `/access/v1/federated/drs/…` and
  `/access/v1/federated/wes/…` took the address from `base_url`. That reaches services inside the
  node's network that are closed to the outside, and on some cloud machines the credentials of the
  machine. The same call with `ads_base_url` **sent the node's key for the access service
  (`ADS_DAC_API_KEY`) to that address**; for this one a token of any content was enough.
  Nodes without `auth.ads_url`, `auth.mode = external` and `discovery.enabled` do not have these
  routes. **If yours has them and others could reach it, replace `ADS_DAC_API_KEY`.**
- **A run with the tag `remote_wes_base_url` was sent to any address**, with the submitter's token.
- **The description of a registered tool was fetched from any address**, and everyone could read it.

Ferrum now calls a peer for a caller only if the service registry lists it or the operator wrote it
into the new setting `discovery.allowed_peer_urls`
(`FERRUM_DISCOVERY__ALLOWED_PEER_URLS`, comma-separated). The access service must be one the node
knows. Descriptions of tools are fetched from public addresses only. **Peers that are neither
registered nor listed now answer 400.**

- **The check for inside addresses missed some ways to write them**: `https://[::1]/`, `localhost.`,
  shared and reserved address ranges. Ferrum's own fetches of addresses that others wrote now check
  redirects and the address behind a name as well.

## [0.5.24] - 2027-01-01

### Security

Found on 2027-01-01 by asking a new node every question as a stranger and as an ordinary signed-in
person. All of it was in v0.5.23 and earlier. **Update every node that more than one person can
reach.** From now on CI asks the same questions (`deploy/scripts/ci-access-check.py`).

**Possible for everyone who was signed in:**

- **Reading the node's secret key and protected files.** `POST /api/v1/drs/objects` accepted any
  stored file by its key, and the new entry had no protection of its own. With the key folder inside
  the objects folder, its place until now, the secret key could be read this way. So could a file
  that belonged to somebody else's dataset or workspace, if its id was known. Now nobody can name a
  file in the key folder. Registering a stored file needs the collector role, and a file that an
  object already uses can be registered only by someone who may read that object.
  **If people you do not fully trust could sign in at your node, treat the node's key as known to
  them.** To look for such entries: `SELECT object_id FROM storage_references WHERE storage_key LIKE
  '%.crypt4gh-keys%'`, and for a file used twice: `SELECT storage_key FROM storage_references GROUP
  BY storage_key HAVING COUNT(*) > 1`. The log of reads is in `drs_access_log`.
- **Taking an object into one's own workspace**, also out of somebody else's. Linking now needs the
  owner, an editor of the workspace it is in, or an administrator.
- **Changing and deleting every object without a dataset or workspace.** Now the owner, an editor of
  its workspace or an administrator can. An object without a recorded owner is for administrators.
- **Reading and cancelling everyone's TES tasks**, with their commands, environment and logs. Now
  only the submitter and administrators can. Tasks from before the update are for administrators.

**Possible without signing in:**

- **Beacon: a `controlled` or `registered` dataset answered variant queries of everyone.** The level
  was checked for pathogen queries only. Who knew a position could ask whether that human variant is
  in the dataset. Variant queries now answer 401 or 403. Datasets that are `public`, which was the
  default, are not affected: check yours with `GET /api/v1/beacon/datasets`.
- **An uploaded VCF file went into a public Beacon dataset**, also on a node with sign-in on. On a
  new node such a dataset is now `controlled` until an administrator opens it. Existing datasets keep
  their level. `ferrum beacon-index` without `--access-level` now creates a `controlled` dataset, as
  its documentation said.
- **The origin graph of an object named files without asking who the caller is**
  (`/objects/{id}/provenance` and `/api/v1/wes/provenance/graph`), if the caller knew the object's
  id. Both now ask the same questions as the object and the run, and leave out other files the caller
  may not see. The list of recent uploads (`/api/v1/ingest/jobs`) needs a sign-in as well.
- **Changing the list of reference genomes.** Now for administrators.

**Not new, but now said at every start:** with `FERRUM_WES_EXECUTOR=local` a workflow has the rights
of the gateway itself. Who may submit a run can then read every stored file and the node's key. The
gateway warns if sign-in is on and no list of allowed workflows is set.

### Changed

- **A new node shows nothing to callers who are not signed in.** Until now, a file that belonged to
  no dataset and no workspace could be listed and read by everyone who reached the node, also with
  `require_auth = true`. The new setting `auth.anonymous_read` (`none`, `metadata`, `all`) decides
  this. Unset, a new node with sign-in on answers `none`.
  **Existing nodes stay as they are** and log a warning at every start. Set
  `FERRUM_AUTH__ANONYMOUS_READ=none` to close yours. The shipped `pilot.toml` and `production.toml`
  now contain `none`. `require_passport_for_bytes` still works. See
  [docs/GA4GH.md](docs/GA4GH.md) and ADR-049.

- **A new installation keeps the encryption key beside the objects, not among them.** With local
  storage and no key folder configured, the key pair is now created in `<objects root>-keys`. Until
  now it lay in `<objects root>/.crypt4gh-keys`, so a copy of the objects folder held the key too.
  **Nothing changes for existing installations:** a key that lies in the old place is used there.
  The old place also stays in use where the objects root is a mount of its own, such as a container
  volume, because a folder beside it would be lost with the container. **If you back up the objects
  folder of a new installation, back up the key folder too, in another place.** Without the key the
  objects cannot be read.

### Fixed

- **`security.allowed_origins` now works for the APIs, and every answer carries the security
  headers.** Both covered only `/health` and unknown paths. So a web page on an address you had
  allowed could still not read from Ferrum, and answers from the APIs came without
  `Content-Security-Policy`, `X-Frame-Options` and the others. No page on an address you had not
  allowed could read anything. With this, the genome viewer igv.js shows regions of an encrypted
  BAM file straight from Ferrum: [docs/HTSGET.md](docs/HTSGET.md).
- **The residency log no longer calls its chain broken to a person who sees only their own entries.**
- **Addresses for administrators answer 401 instead of 500** to callers who are not signed in.
- **htsget tickets name the caller's sign-in for the data addresses.** Clients send with each
  address what the ticket names, and nothing more. So a signed-in person got the ticket, but a 401
  for protected data. Such tickets are sent with `Cache-Control: no-store`.
- **An uploaded HTML report opens in a sandbox** (`/objects/{id}/view`). Its scripts run, but they
  reach neither Ferrum nor the session of the person who opens it.

## [0.5.23] - 2027-01-01

### Added

- **nf-core pipelines can read stored objects.** They name their data in a table of samples, and
  Ferrum replaced `drs://` only in the parameters. It now does so in attached tables too, under the
  same access check, and the objects appear in the run's origin graph. nf-core also refuses an
  address that does not end in `.fastq.gz`. Links for tables and for Nextflow's parameters now end
  in the object's file name, with the token before it. Other engines get the same links as before.
  **Update HELIOS to 0.4.1 first:** older versions would write that token into their reports.

- **A Nextflow run can choose its profile and the pipeline's version**, with `profile` and
  `revision` in `workflow_engine_parameters`. Where `allowed_workflow_sources` is set, a revision has
  to be on the list itself.

- **nf-core/viralrecon runs through Ferrum on GitHub**, unchanged, with its own small test data stored
  encrypted, and is compared with Nextflow alone. Consensus sequences, variants and lineages are equal
  byte by byte. HELIOS seals the run.

- **The official CWL conformance tests run through Ferrum.** `tools/cwl-over-wes` lets `cwltest` use
  Ferrum's WES as if it were `cwltool`. A workflow on GitHub runs the 378 tests with cwltool alone,
  through Ferrum, and through Ferrum with every input stored encrypted first, and compares them test
  by test.

- **CWL steps know the size of a stored input.** Ferrum takes it from the catalogue. cwltool does not
  know it for a file behind an address, and a step that chooses its memory by it failed.

- **Cromwell's metadata is kept** as `cromwell-metadata.json` in the run's folder: its version, the
  containers and what each call read. HELIOS 0.4.0 reads it.

### Fixed

- **Parameters were dropped without a word** for Snakemake, and for Nextflow and CWL on Slurm. Such a
  run computed on the workflow's defaults. They now get their parameters.

- **The documentation named the engine settings `workflow_engine_params`**, which was ignored in a
  JSON request. The standard's name is `workflow_engine_parameters`. Both work now, and settings that
  never had an effect are gone from the page.

- **A run is COMPLETE only when its output is in the log files.** Ferrum looked at the engine's process
  alone. A client that asked for stdout at once could get it without the last lines. For CWL that is
  the result itself.

- **One byte that is not UTF-8 no longer ends the engine's log.** Ferrum stopped reading there, and an
  engine whose output nobody reads can be stopped by the operating system. Output is now kept byte
  for byte.

- **An empty file can be uploaded.** It was refused with "no file in multipart". Pipelines write them
  all the time: a list without hits, a marker, an error log.

- **A CWL run no longer leaves its fetched files in `/tmp`.** cwltool does not delete them, and for an
  encrypted object that was its plaintext. They now stay in the run's folder.

- **A shutdown now waits for downloads with a file name in the address**, as it did for the others.

## [0.5.22] - 2026-12-31

### Added

- **A signed record of every run without a command.** HELIOS 0.3.0 has `helios ferrum-watch`, which
  runs next to Ferrum and seals each finished run over the standard API. Here are the service file
  (`deploy/systemd/helios-ferrum-watch.service`), a compose overlay
  (`deploy/docker-compose.helios.yml`) and a page that says what such a record proves and what it
  does not (`docs/PROVENANCE.md`).

- **A warning when the secret key lies with the data.** Without a setting the Crypt4GH key is kept
  inside the folder of the objects it opens. That protects a single copied file, not a stolen disk
  or backup. The gateway now says so at every start and names the setting that changes it.

### Fixed

- **A node no longer offers a workflow type whose engine image it forbids.** With
  `FERRUM_TES_ALLOWED_IMAGES` set and Cromwell not on it, `service-info` still listed WDL, and such
  a run was accepted and then failed with 500. The type is now left out, the reason stands in
  `ferrum_workflow_types_unavailable`, and a run is refused with 400 and that reason. The same
  holds for CWL, Nextflow and Snakemake, and for engines that cannot hand their jobs to TES.

- **`GET /ga4gh/beacon/v2/` was 404.** The root document only answered without the last slash. Both
  work now, for every GA4GH service that has one.

- **A run over TES always has a start time.** One that ended before anyone asked for its state had
  only an end time. It now gets the time at which it was submitted.

- **A run that is refused because of its input is marked as failed at once.** It stood in the list
  as `QUEUED` for two minutes or more.

- `docs/GA4GH.md` said that Beacon has no access levels. It has had them since v0.4.1.

### Changed

- **Registering many files is about 80 times faster.** `POST /api/v1/ingest/register` wrote every
  file of a request on its own: the object, its owner, its line in the residency log and its node
  in the provenance graph, each with a commit. The log is a chain, so all requests also queued for
  it, one entry at a time. On a cloud server that gave about 250 files per second, however many
  requests ran side by side. A request is now written in a few steps, whatever its size. One
  million files of 1 kB, 1,000 in a request, 8 requests at a time, Postgres 16: 244 files per
  second before, 20,600 after, measured on one machine whose disk was slowed down to the speed of
  that server. The order of the log and its chain are the same as before. Requests with a single
  file are as fast as they were. Object storage (S3) was not measured: Ferrum asks it about every
  file first, which takes its own time.

- **A request with a mistake registers nothing.** A file that is missing or has another size already
  refused the whole request. Other mistakes, such as a key that is not allowed in the middle of the
  list, left the files before it registered. Now nothing is written before every item was checked.

## [0.5.21] - 2026-12-30

### Fixed

- **WDL over TES starts its containers again.** From v0.3.25 to v0.5.20 every WDL task that
  names an image failed over TES with "No coercion defined from ... Containers to 'String?'".
  v0.3.25 turned Cromwell's hash lookup off, and the Cromwell it was pinned to (a snapshot
  between 92 and 93) only passes the image name on when that lookup found a digest. Cromwell is
  now 91, the last release without that fault. On v0.5.20 the same result without an upgrade:
  `FERRUM_WES_TES_IMAGE_WDL=broadinstitute/cromwell:91`. Run against a real Docker TES: a WDL
  without inputs, one with a plaintext and one with a Crypt4GH object from DRS, and one that has
  to fail. WDL with miniwdl, locally or on Slurm, was never affected. With Cromwell there
  (`FERRUM_WES_CROMWELL_JAR`), do not use 92 for workflows that name an image.

- **The clearinghouse in the images is the one that `VERSIONS.lock` names.** Ferrum compiles it
  from the tag in `crates/ferrum-core/Cargo.toml`, and that still said ga4gh-infra v0.2.17. Now
  v0.2.19. The clearinghouse's own code is the same in both, only the shared types got one field.
  Older defaults in the Dockerfiles (v0.2.13), in the local infra overlay (0.2.9), in the Helm
  example (v0.3.3) and in the hint of `install.sh` (v0.2.0) moved with it.

## [0.5.20] - 2026-12-29

Integrity on the paths that hand out bytes, and workflow engines that say what they can
actually do. One change inside this window was a regression against v0.5.19 and never reached
a release; it is listed below as a regression rather than left out.

### Fixed

- **A registered object whose file changed is refused instead of served.** `register` with kind
  `existing_object` never copies the file, so it can be rewritten afterwards. `/stream` bounded
  the response by the size in the catalogue, so a file that had grown was served at its old
  length and the response ended cleanly -- the same failure v0.5.19 closed for a corrupted
  Crypt4GH object, with the opposite behaviour. Size and a version mark (modification time on
  disk, ETag on S3) are now compared at `/stream`, at `/access` before a presigned URL is handed
  out, and before a workflow input is resolved. The mark catches a change that keeps the length,
  which size alone cannot. An intended change is re-registered or confirmed with
  `POST /api/v1/ingest/register/confirm`.
- **Regression, introduced and corrected in this window: every full download of a Crypt4GH
  object was refused with 500.** The first version of the size comparison above read the size
  from the storage for any object without a plaintext view, and a whole-object request builds no
  such view. The catalogue holds the plaintext size and the stored file is the longer ciphertext,
  so the two never matched. Reproduced on local disk and on S3 by Alexander against a built
  `main`; v0.5.19 was never affected and no release carried it. The test that should have caught
  it recorded the ciphertext size in its fixture, where ingest records the plaintext size, so it
  stayed green while every real object was refused; the fixture is corrected and now fails if the
  guard is removed.
- **A `url`-registered object can be a workflow input.** It fell through to the `/stream` branch,
  so the engine was handed a URL for bytes this node does not store and the run failed with 400.
  The engine now gets the registered URL, re-checked against the same SSRF policy registration
  used -- there Ferrum would fetch it, here the engine does.
- **A configured WDL engine that is not present stops the start.** `FERRUM_WES_WDL_ENGINE` or
  `FERRUM_WES_CROMWELL_JAR` set with nothing behind it used to start happily and fail at the
  first run. No published image carries a WDL engine; the refusal says so and names the setting.
  A node that configures neither is unaffected.
- **A failed decryption no longer writes ~300 kB to the log.** The cap added in v0.5.19 sat
  inside `DecryptingReader` while `/stream` logs the error from `stream_decrypt`. The cause was
  upstream: `crypt4gh`'s `UnableToDecryptBlock` carried the block and printed it, 327,716
  characters for one failed 64 KiB segment. Fixed in `crypt4gh-rs` v0.4.1-s4.5 and capped here on
  the error's own Display, so no log site can leak it.
- The standalone WES binary builds again with features `standalone,discovery` together.
- **Two faults in the hard-linked inputs below, both found and corrected before any release
  carried them.** Two objects can share a name -- `reads.fastq` of two samples -- and the second
  was given the link of the first, so a workflow computed on the wrong file and reported success;
  a taken name is now reused only when it is the same file (device and inode), and otherwise the
  link goes into a numbered subdirectory under its own name. And the engine was handed a
  `file://` URL, which miniwdl reads as a relative file name and ends with "File not found", so
  with `drs.workflow_input_local_roots` set every WDL run with a linked input failed; it is a
  bare absolute path now, which every engine here reads.

### Added

- **A node advertises only the workflow types it can run.** `service-info`'s
  `workflow_type_versions` was a fixed list per executor, so every node promised Nextflow, CWL,
  Snakemake and WDL whether or not any of them was installed -- and no published image carries a
  workflow engine at all. Each executor now reports why it cannot run anything here, those types
  are left out, and the reason is in the tag `ferrum_workflow_types_unavailable`. A submission of
  such a type is refused with the same sentence instead of failing inside the engine. A TES
  backend needs nothing installed here, so its types are still advertised -- but a TES that does
  not answer is not.
- **A configured WDL engine that is not present stops the start**, naming the setting. A node that
  configures neither variable is unaffected.
- **Every engine can hand its work to TES** with `FERRUM_WES_TES_NATIVE`, instead of running it
  inside the driver container: Nextflow through the `nf-ga4gh` plugin, Snakemake through its TES
  executor plugin, Cromwell through a TES backend in its configuration, and CWL through `cwl-tes`.
  Each needs a newer engine or another image than Ferrum's defaults, and a mismatch refuses the
  submission naming what to change rather than quietly running one big task. `cwl-tes` is a
  different program from `cwltool` and Ferrum names no image for it, so one must be given.
  **No run has gone through any of this against a real TES**; the tests hold the generated
  configuration and the refusals, not a working pipeline.

- **A workflow input on a shared filesystem is hard-linked, not copied (ADR-048).** The engine
  fetched every input over HTTP and wrote the bytes into its own work directory, so a registered
  200 GB input was written out once per run. Set `drs.workflow_input_local_roots` to the storage
  roots a workflow may read from directly; the object is then hard-linked into the run's
  `inputs/` directory, which costs no time and no space at any size, and the link carries the
  object's name rather than `stream`. Never the storage path itself, which would expose every
  sibling. Encrypted objects keep `/stream`, TES runs are excluded, and the URL stays the
  fallback, so nothing that worked can now fail.
- **Runs survive a restart of the service.**



### Changed

- `crypt4gh` moves to `v0.4.1-s4.6`, which carries the capped error message and two dependency
  updates.
- Dependency updates across the Rust workspace and the UI, all patch or minor.

## [0.5.19] - 2026-12-28

A fix release. Two of the holes below were described in this repository while still open
in v0.5.18, and the third hands a caller part of an object and calls it whole -- on the
path Crypt4GH objects take, which is the default (ADR-041). Operators running v0.5.18
should move.

The `drs://` resolution in **Added** is new and proved by unit tests only: no real
workflow has run against a real engine with it. Slurm, a real TES server and Cromwell 93
are unexercised, and TheiaProk/TheiaCoV have not been run with their real containers.
Without `drs.workflow_input_secret` the feature does not start at all and a `drs://` input
is refused with a message naming the setting, so it fails closed rather than halfway.

### Security
- **An attachment can no longer become the workflow engine.** Local and Slurm WDL runs
  started `java -jar cromwell.jar` in the run directory, which is also where a caller's
  `workflow_attachment` files are written. A file attached as `cromwell.jar` was run as
  code on the host, past `allowed_workflow_sources`. The JAR now comes from
  `FERRUM_WES_CROMWELL_JAR` and has to be an absolute path.
- **An attached `nextflow.config` no longer gets around the allowlist.** Nextflow runs
  that file as code when it starts. With `allowed_workflow_sources` set, a caller could
  attach one to an allowed workflow and run code of their own on the host. Such a request
  is now answered with 400, other spellings included. Without an allowlist nothing changes:
  a caller may run any workflow there. Affects runs WES starts itself (local or Slurm),
  not TES.

### Fixed
- **A stream that ends early no longer looks like a complete object.** `/stream` sends its
  status before the body and ran its producer in a detached task whose failure was only
  logged, so a decryption error, a storage read error or a read timeout ended the response
  cleanly with HTTP 200. One flipped bit in a stored Crypt4GH object delivered 131,072 of
  324,003 bytes and reported success; a workflow would have analysed that truncated genome.
  The failure now travels the body's own channel, so the response is aborted and a client
  sees a truncated message. All three streaming paths were affected, not only the
  encrypted one: the plaintext path broke its read loop on a storage error or a read
  timeout just as quietly.
- **WDL workflows made of several files run.** A relative import such as
  `import "../../tasks/x.wdl"` failed over TES, because only the one file was downloaded.
  The engine now gets the original URL or path (ADR-046).
- **WDL inputs reach Slurm.** `workflow_params` were not passed to Cromwell there.
- **Local Cromwell runs without a network.** It no longer asks a registry for the digest
  of images that are already on the node.
- A Crypt4GH decryption failure no longer writes about 290 kB of decimal numbers to the
  log: the upstream error prints the offending block with `{:?}`, and that rendering is now
  capped.
- Standalone `ferrum-wes` builds again: `main.rs` passed one argument too many to
  `routers()`, so `cargo build -p ferrum-wes` failed on `main` while the gateway was fine.

### Added
- **WES resolves `drs://` URIs in `workflow_params`** to URLs a workflow engine fetches
  itself, under the submitter's own read access (ADR-047). The documentation had promised
  this for Nextflow, CWL, Snakemake and WDL; no code did it, so a workflow could not read
  the objects stored beside it. Crypt4GH objects go through `/stream`, which decrypts
  server-side; a plaintext object on S3 or MinIO gets a presigned URL so Ferrum stays out
  of the data path. The link is built from `FERRUM_PUBLIC_BASE_URL` and ends in the
  object's file name, so an engine keying on `.fastq.gz` sees it. An input that cannot be
  resolved refuses the run, naming the URI and the reason.
- `drs.workflow_input_secret` signs the short-lived per-object capability a workflow engine
  carries. It must not be `auth.jwt_secret`: a token signed with the secret this node
  validates incoming Passports with would be accepted as a Passport.
- **miniwdl as a WDL engine** for local and Slurm runs: `FERRUM_WES_WDL_ENGINE=miniwdl`.

### Changed
- Local and Slurm WDL runs need `FERRUM_WES_CROMWELL_JAR` or
  `FERRUM_WES_WDL_ENGINE=miniwdl`. Without either the run is refused with a message that
  names the setting.

## [0.5.18] - 2026-12-27

### Changed
- **The image carries ga4gh-infra 0.2.18.** `GA4GH_INFRA_REF` is a Docker build argument:
  the gateway images clone the clearinghouse at that ref and compile it in, so the pin is
  part of the image rather than a note beside it. The bump to `ga4gh-infra-v0.2.18` landed
  two commits after the v0.5.17 tag was cut, which left every v0.5.17 image embedding
  0.2.17 while the repository said 0.2.18 -- a pin that is true of `main` and not of what
  anyone runs. This release is that pin reaching an image, and nothing else.
  Nothing in 0.2.18 that a Ferrum image uses is known to have changed: its entries describe
  the DAC review queue, the admin interface and audit event types, which live in the
  ga4gh-infra services and not in the `ga4gh-clearinghouse` crate Ferrum links for
  `external-auth`. The release exists because "the image contains the pin we publish" is a
  property worth holding even when no behaviour depends on it today, and because a reader
  comparing `VERSIONS.lock` against a running container should not find them disagreeing.


## [0.5.17] - 2026-12-27

### Fixed
- **The services announced the wrong version.** Every GA4GH `service-info` answers with
  `env!("CARGO_PKG_VERSION")`, and all 34 crates carried their own `version`, each stuck
  at `0.5.12` while the product was released four times past it. A public host running
  v0.5.16 therefore told federation peers and conformance tools that it was 0.5.12 --
  measured on the demo, which is how it was found. For a product whose argument is
  standards conformance, that is the one field a peer actually reads.
  There is one version now, in `[workspace.package]`, inherited by all 34 (
  `ferrum-meta-connect` keeps its own 0.1.0 on purpose). Bumping one line moves the
  whole workspace, and both release workflows plus `pre-tag-gate.sh` refuse a tag whose
  version disagrees with it, so bookkeeping nothing reads cannot drift away from the
  number every peer reads.
- **Four version numbers, none of them the release.** The crate version was not the only
  one adrift. `deploy/helm/Chart.yaml`, `deploy/helm/values.yaml` and `deploy/.env.example`
  sat together at 0.5.10 -- what a customer deploys -- while `VERSIONS.lock` said v0.5.12,
  which is what CI tags local images, and the released tag was v0.5.16. The CI check that
  existed held three of them to *each other* and to nothing outside, so they could all be
  wrong together, and were. They now all derive from `[workspace.package].version`, and CI
  compares each against it. Found by the suite coherence checker, which reported Ferrum's
  own `VERSIONS.lock` as drifted from the published join.


## [0.5.16] - 2026-12-27

### Security
- **One byte-access policy, at both doors.** An htsget ticket carries object bytes --
  inline `data:` URLs for encrypted objects, DRS `/stream` URLs with Range headers for
  plain ones -- so it answers the same question `/stream` and `/access/*` answer. It
  used to answer it on its own, and differently, in three ways. It never read
  `require_passport_for_bytes`, although ADR-030 defines that switch as applying "even
  for unbound objects". It treated an object as access-controlled when it carried a
  `dataset_id`, where DRS counts a `workspace_id` too, so a workspace object with no
  dataset was refused at one door and served at the other. And because the bytes are
  inlined into the ticket, a reverse proxy gating the DRS byte paths never saw them.
  Measured against a host with the switch on: `/api/v1/drs/objects/<id>/stream` refused
  an anonymous caller while the htsget ticket for the same object returned real BGZF.
  The decision now comes from one implementation, reached through a new
  `ferrum_core::ObjectByteAccess` so the byte-serving crates need no dependency on DRS,
  and the gateway composes them as it already did for the catalog and the storage.
  An unbound object stays readable without a Passport when the switch is off, which is
  what a public reference file is for; what changed is that the host's own switch now
  reaches this door, and that "bound" means the same thing at both.
- **The sync queue answers operators, not strangers.** `/api/v1/sync/push`, `/export`
  and `/import` each refuse a caller without `ferrum:sync_operator` or `ferrum:admin`.
  `/status` and `/enqueue` took no claims at all: an anonymous `GET
  /api/v1/sync/status` answered 200 with the queue -- the object ids and the nodes they
  are bound for -- and `/enqueue` would have let a stranger schedule a transfer. All
  five now share one predicate, because a second rule for one surface is how two doors
  come to disagree.

### Fixed
- **Nine Beacon tests can now fail.** Each began `match std::env::var("DATABASE_URL")
  { Ok(v) => v, Err(_) => return }`, and a `return` from a Rust test is a pass: without
  the variable all nine reported green while touching nothing. CI runs them -- `make
  prove` is `cargo test --workspace --all-targets` -- but no workflow sets
  `DATABASE_URL`, and CI's own Postgres services export `PROFILE_DATABASE_URL`, so
  every CI run has invoked these nine and every one of them returned on the first
  line. They now say they skipped, and where the caller declares a database will be
  there (`FERRUM_REQUIRE_DB_TESTS=1`) a missing one is a failure instead of a shrug.
- **Two documents now describe what the code does.** `SECURITY.md` said ingest
  encryption is off by default and named `default_encrypt_upload=false`; the default is
  `true` (ADR-041), as COMPLIANCE.md and CRYPT4GH.md both say. The sentence now names
  the key and not a value, so there is one fewer copy of the fact to go stale.
  `services/ui/README.md` said the Passport JWT is "kept in memory only"; `auth.ts`
  mirrored it into `sessionStorage` *and* `localStorage`, where any script on the origin
  could read it and nothing expired it.

### Changed
- **Nothing is published for a commit CI has not passed.** CI here runs on
  `workflow_dispatch` only, which is a defensible trade on a private repository with one
  author -- but it leaves "green" meaning "someone remembered to click". `release.yml`
  and `ghcr.yml` now both start with a job that refuses the release unless a successful
  CI run exists for that exact commit, and every publishing job waits on it. `ghcr.yml`
  matters more than `release.yml` here: the images a deployment pins are built there, so
  gating only the binaries would have left the path to a server open. A dispatched image
  build is not blocked -- building one variant by hand is how a problem gets
  investigated -- but it says in the run summary that the commit is unproven, because a
  hand-built image can still end up pinned. `deploy/scripts/pre-tag-gate.sh` asks the
  same question before the tag is pushed, so the version number is not spent finding
  out. `ci-publishing-waits-for-the-gate.py` holds the arrangement: a job added later
  without `needs:` would publish exactly as before while the gate reported success
  beside it, which is the kind of gap that shows up as silence.
- **The Passport lives for the tab.** A GA4GH Passport is a bearer credential for
  controlled-access genomic data, and it was written to `localStorage` as well as
  `sessionStorage`, unconditionally, with no way to ask for less: it outlived the
  browser being closed and was there the next morning for whoever opened the laptop.
  It is now kept in `sessionStorage` only, so a reload and in-app navigation keep the
  session and closing the tab ends it; a session meant to last longer is re-acquired
  through the silent-renew path rather than from a copy left in the browser. A token
  written by an earlier build is read from `localStorage` once, moved, and cleared, so
  nobody signed in before this change is stranded -- and a sign-out now clears both.

## [0.5.15] - 2026-12-26

### Added
- **A way back out of the interface.** Opening Ferrum from a site that launched it left a
  reader with no route back: the interface fills the window, carries its own navigation,
  and names nothing outside itself. The browser's back button still worked, but a person
  who had followed two links inside no longer trusted it to land anywhere useful. The
  gateway now reports `home_url` in `GET /admin/config`, read from `FERRUM_UI_HOME_URL`,
  and the interface renders a link back to it. Unset means no link at all, which is the
  right answer for a customer deployment: it was not launched from anywhere, and a button
  promising a return that does not exist would be a lie.

## [0.5.14] - 2026-12-26

### Fixed
- **The UI image builds again.** A symlink to a build machine's own path had been
  committed under `services/ui/node_modules`, where the Docker context copied it over the
  directory `npm ci` had just created, and the image build failed outright. The link is
  gone, `.gitignore` now matches a `node_modules` of either kind (a trailing slash matches
  only directories, and a symlink is a file, which is how this got in), the UI build
  context excludes it through a new `.dockerignore`, and CI fails on any tracked symlink
  that points outside the repository.

## [0.5.13] - 2026-12-26

### Added
- **Each part of the interface points at the page that explains it.** A small "What is
  this?" link next to the Beacon explorer, a run and the access list, resolving to the
  documentation site named by the gateway's `docs_url`. Ten subjects, one page each.
  Without a `docs_url` configured the links are simply not rendered, so a deployment that
  publishes no documentation does not grow dead ends.
- **The gateway can name where the explanations live.** `GET /admin/config` gained
  `docs_url`, read from `FERRUM_UI_DOCS_URL`, alongside `assistant_url`. Omitted entirely
  when unset rather than sent as null.
- **Say which run a result came from.** A run page can produce a reference -- id, state,
  and a link -- once the run has settled, so a figure in a report can be traced back to
  the execution that produced it. Unsettled runs offer nothing, because a reference to a
  result that may still change is worse than none.
- **The assistant opens on the variant you just asked about.** The link from a Beacon
  result carries the query into the research assistant instead of opening it empty.
- **Which of the genes I watch are here.** The pathogen search takes a list of genes and
  answers as a table: found with a count, found nowhere, and -- separately -- not asked
  anywhere that could answer. A zero where a node stayed silent reads "none where we
  could look", not "none".
- **Read up on a workflow without losing the run.** A link from a run to the literature
  on its workflow. Deliberately a link and not a panel: the assistant's search endpoint
  requires a session, so an inline panel needs either a framed session or a gateway
  proxy, and that is a deployment decision rather than interface work.

- A separate access route for pathogen data, decided by DUO codes (F2). A human genome is
  reached through a DAC grant; an isolate cannot be, because nobody consents on its behalf
  and the conditions arrive published beside the data. `[pathogen_access]` records a
  dataset's DUO codes, and that dataset is decided by them while every other dataset keeps
  the grant route unchanged — the grant policy is told which datasets are not its to decide
  and abstains, so a pathogen dataset is never refused for lacking a grant it never had.
  The node decides DUO:0000004, 0000006, 0000025, 0000026 and 0000027, records 0000019 and
  0000029 as obligations it cannot check, and **refuses any code it does not decide**,
  naming it. A dataset on this route with no recorded code is refused as well. A project is
  proved by a `project:<id>` scope from the reader's broker, never by what the reader says.
  See docs/PATHOGEN-ACCESS.md.

### Fixed
- **A federated count says how much of the network it covers.** A count across nodes
  where some did not answer was shown as a plain number. It now states how many nodes
  answered, and says "in the nodes that answered" when the coverage is partial. A number
  that quietly omits a silent node is the kind of wrong that reads as right.
- **The request form asks for what the service requires.** The justification field was
  optional in the form and mandatory at the service, so a request could only fail after
  being sent. It is marked required, counts the characters still needed, and the submit
  button stays disabled until the text would be accepted.
- **What the interface actually shows.** Five defects found by rendering the built UI and
  looking at it rather than reading its source: a share link pointed at `/runs/<id>` when
  the route is `/workflows/runs/$runId` (a test now reads the path out of the router, so
  the two cannot drift); the primary button's sky blue gave white text 2.86:1 in dark and
  3.66:1 in light and is now brand teal; the footer's hard-coded year; the footer's grey
  utility classes in place of theme tokens; and the run badge printing the raw WES state,
  which now uses the translated label -- with `EXECUTOR_ERROR` reading "workflow error"
  and `SYSTEM_ERROR` "platform error", because a user can act on the difference.
- **The brand tokens are the brand.** The token stylesheet carried approximations of the
  Synaptic Four palette rather than its values. Measured values now, with the focus ring
  per theme (8.54:1 on the dark default, 17.35:1 in light), and the fonts shipped with
  their licence instead of fetched.
- **A reference page typed without its trailing slash.** `/ga4gh/<service>/<version>/swagger-ui`
  redirected to `/swagger-ui/` at the host root and 404ed, for all nine mounted services:
  the redirect was built by the inner router, which does not know its mount prefix.
  `mount_service` now re-adds the prefix to root-relative `Location` headers.
- **F7: `ena-sample`, the step before the reads.** A profile that writes the XML registering
  an isolate as a sample at ENA. `ena-reads` needs a SAMPLE that already exists there and
  says so in its own notes, so a lab following Ferrum had the manifest for step two and
  nothing for step one. The document's shape and the three documented essentials -- the
  submitter's alias, the species-level taxon id, the checklist as a tag/value pair -- come
  from ENA's page for registering samples programmatically; the mandatory fields of a
  particular checklist are not shipped, because they live with the checklist and inventing
  them would be worse than leaving them out. Profiles gained a `xml` file kind for it, with
  the element names in the profile rather than in the code. Tests hold the two mistakes a
  hand-written sample XML makes: the checklist as an XML attribute, and an unescaped
  ampersand in a title.
- **N4: a lean node can decide about its own data.** `deploy/lean-node/docker-compose.ads.yml`
  adds the GA4GH Access Decision Service to the lean node on SQLite and points Ferrum at it,
  so the institute that holds the data decides who may read it instead of asking the hub.
  One extra container at 23 MB measured, no Postgres; the node's own 512 MB budget is
  unchanged. `ads.toml.example` is the configuration, and `check-ads.sh` refuses a deploy
  where the node and its ADS trust different brokers — a mismatch that otherwise accepts a
  researcher's passport and then refuses them with nothing in either log saying why.
  `test-check-ads.sh` covers eleven such cases and CI runs it, along with a merge of the
  overlay with the base compose file. Signed visas and a DAC browser still need the full
  stack, and the profile says so rather than failing obscurely.

- **A GISAID package no longer carries bases nobody sequenced.** Both callers of
  `GisaidEntry::from_package_row` passed the literal `NNNNATCGATCG`, so every package
  Ferrum built wrote twelve invented bases into `sequences.fasta` under the isolate's own
  name — in a file whose entire purpose is to be submitted to an archive. The sequence is
  now `Option<&str>`, so a caller has to say whether it has one; a caller that cannot read
  the object's bytes passes `None`. An entry without a sequence gets no FASTA record at
  all (">name" with an empty line is a different claim), `missing_required` names it, and
  `metadata.txt` in the archive carries `entries_without_sequence`, `submittable=no` and a
  line saying Ferrum invented nothing. `ferrum outbreak package` prints, per entry, what is
  missing. Four tests unpack a built archive and hold each of these.

- The userinfo visa cache tests no longer fail each other. The cache is one static map for
  the whole process and every one of those tests begins by emptying it, so one test's
  `clear` could land between another's write and its read. It showed up on 23 Dec 2026 as
  two failures in a change that touched none of that code — the worst kind of red, the kind
  that sends someone looking in the wrong place. Reproduced at 1 run in 40 on `main` and 0
  in 60 with the fix: the tests that use the cache now take a lock first (a tokio lock,
  since they await while holding it).

## [0.5.12] - 2026-12-23

### Added
- A lean node as a profile an operator can copy (N1): `deploy/lean-node/` runs one Ferrum
  process, SQLite and local files behind Caddy — two containers, no Postgres, no object
  store. For an institute without a platform team, and for the second node of a
  federation, which accepts other brokers through `TRUSTED_ISSUERS` and mints nothing. The
  memory figure is measured, not estimated: 19 MB peak resident at rest and under light
  traffic, checked in CI against a 128 MB ceiling, with the container capped at 512 MB so
  streaming has room. See `deploy/lean-node/README.md` for what it does not cover.
- `ferrum-checks` as an image (A10): `ghcr.io/synapticfour/ferrum-checks`, one static
  binary on distroless (~10 MB, amd64 and arm64), so the checks can run next to the node
  an operator actually runs instead of only against a gateway built in the same CI job.
  GA4GH conformance stays HelixTest (ADR-042). See docs/IMAGE-VARIANTS.md.

- A node can trust more than one Passport issuer (N2): `[[auth.trusted_issuers]]` in the
  config, or `FERRUM_AUTH__TRUSTED_ISSUERS="iss=jwks_url,…"`. Each issuer is verified
  against its own JWKS — keys are never shared, an entry without both halves or with a
  JWKS that is not http(s) is dropped with a warning, the audience check applies to every
  issuer, and the primary issuer is not trusted twice. A second node in another country
  can now run its own broker instead of hanging on the first node's. See docs/FEDERATION.md.

- `ferrum submission list|check|package`: submission packages driven by profiles under
  `profiles/submission/`, data rather than code, each naming the specification it was
  written from and the day it was read. `check` says what an archive would refuse before
  anything is sent; `--split` writes one package per record for archives whose manifest
  describes a single run. First profile: ENA raw reads (Webin-CLI). New crate
  `ferrum-submission`; see docs/SUBMISSION-PROFILES.md (F7).
- An experimental profile for Africa CDC's AGARI, Klebsiella: field names, statuses and
  restricted vocabularies from the published Klebsiella genome metadata standard that the
  Africa CDC / ASLM / PHA4GE collaboration builds on. AGARI validates against its own
  spreadsheet, so the profile says `status = "experimental"`, and `list`, the check report
  and the package manifest all show it. `required_if` expresses a standard's conditional
  fields ("required if Infection = 'Infection'").

### Fixed
- The GISAID package no longer states what no laboratory recorded. It wrote `ONT` as the
  sequencing technology, `original` as the passage, `unknown` for age, gender and clade,
  and `2025-01-01` as the collection date when none was recorded, for every entry. Those
  columns are now empty when the metadata has no value, and `GisaidEntry::missing_required`
  names what a submitter still has to fill in. A comma in a laboratory's own text no longer
  shifts the columns after it.
- Both shipped profiles lost their notes: `notes` stood after `[source]` in the TOML, which
  made it a key of that table, and serde dropped it silently. The profile structs now
  refuse unknown keys, and a test reads the notes back.
- docs/OUTBREAK-MODE.md and docs/AFRICA-DEPLOYMENT.md told operators to run
  `ferrum outbreak package`. No such command existed; the packaging function was reachable
  from the library only. Both pages now say what is there.

## [0.5.11] - 2026-12-22

Tag `v0.5.11`. FASTA slices for pathogen assemblies (F4): `GET /api/v1/drs/objects/{id}/sequence` returns a region of a FASTA object by sequence name, `start` and `end` (0-based, half-open, as in htsget and refget), or the object's sequence index when no name is given; objects stored as Crypt4GH, which is the default, are read through the node's plaintext view, and the stored SHA-256, the plaintext's, is verified on serve. The object is read in memory, so it is capped (64 MiB stored and unpacked, 10 M bases a slice) and a human-genome-sized FASTA is out of scope; a roadmap note in `docs/AFRICA-DEPLOYMENT.md` records what ranged slices would need. htsget region tickets are now proved for a pathogen contig, not only for `chr*`. A WES template that runs a real tool, `tools/workflows/amr-profile.wdl`: AMRFinderPlus from a digest-pinned image whose own database travels with it, so the run needs no network. No migration.

### Added

- **FASTA slices: `GET /api/v1/drs/objects/{id}/sequence` (F4).** A region of a FASTA object by sequence name, `start` and `end`, 0-based and half-open as in htsget and refget, wrapped at `line_width` (0 for one line); without `name` the answer is the object's sequence index (every sequence with its length). htsget covers reads and variants only, so this is a Ferrum endpoint under `/api/v1/drs` (ADR-042). Gzip and bgzip objects are unpacked, because the catalog holds assemblies as INSDC publishes them; the object is read in memory, capped at 64 MiB stored and unpacked, and a slice at 10 M bases, with 413 and the cap in the message beyond that. The access check and the access log are the ones that guard the bytes themselves, and the stored SHA-256 is verified on serve. Objects that are Crypt4GH at rest, which is the default (ADR-041), are read through the node's plaintext view, the same one `/stream` and htsget use, so encryption at rest costs the caller nothing; a node with `encryption.crypt4gh_decrypt_stream = false` says so instead. See `docs/AFRICA-DEPLOYMENT.md`.

- **WES template that runs a real tool: `tools/workflows/amr-profile.wdl`.** AMR profile of one assembled pathogen isolate with NCBI AMRFinderPlus, from a digest-pinned image whose own database travels with it (4.2.7 with database 2026-10-29.1), so the run needs no network. Reports resistance, stress and virulence genes, and with an organism group the point mutations known for that organism. It does not fetch the DRS object, does not register the result, and does not write `pathogen_annotations`. Measured with half a core on a shared x86 server (22 Dec 2026): 164 s for Salmonella Typhi, 218 s for Klebsiella pneumoniae, 619 s for Vibrio cholerae. See `docs/AFRICA-DEPLOYMENT.md`.

### Changed

- **Pins: published v0.5.10 images.** Demo Compose `:v0.5.10-full-infra` and UI `:v0.5.10` by digest, Helm chart 0.5.10, `.env.example` `FERRUM_VERSION=v0.5.10`, BUILDING-BLOCKS examples.

## [0.5.10] - 2026-12-21

Tag `v0.5.10`. Uploads in the provenance graph (P2): every upload is an `ingest` node with channel, time, origin node and, when given, the sample origin; who uploaded is shown only to admins and the uploader. USB handover over HTTP (A8): `GET /api/v1/sync/export` on a field node, `POST /api/v1/sync/import` on the hub, with a checksum check per object. Residency log (D1): optional pseudonymous requesters and retention with verifiable archive segments. One migration (`20261221000001`, table `residency_audit_checkpoints` and a narrower delete trigger); a v0.5.9 database upgrades on start. Everything new is off by default except the ingest nodes, which need the Postgres provenance store.

### Added

- **Residency log: pseudonyms and retention (D1).** `[audit] pseudonymize_requesters` stores requesters as `psn:` + HMAC-SHA-256 of the subject under a node key (`pseudonym_key_file`, created 0600 on first start); destroying the key unlinks them, and requesters still find their own entries. `[audit] retention_days` + `archive_dir` archive older entries once a day into verifiable JSON Lines segments with a checkpoint (`residency_audit_checkpoints`, migration `20261221000001`), remove them from the table and append `residency_archived` with the file's SHA-256; the remaining chain verifies from the checkpoint. Only checkpointed rows can be deleted; checkpoints are append-only. Off by default. See `docs/DATA-RESIDENCY-AUDIT.md` (tests `residency_retention`, `residency_pseudonyms`).
- **Uploads in the provenance graph (P2).** Every upload is an `ingest` node with an `ingested` edge to its object: who sent it (subject, team), when, over which channel (`api`, `ui` when a form says `channel=ui`, `api_chunked`, `ont`, `edge_sync`, `usb_import`, `path_import`, `url_register`, `api_register`), the file name, the field node it came from (`origin`) and, when given, where the sample came from (form field `sample_origin`, a JSON object; ONT runs fill it from their collection data). New `[ingest] require_sample_origin` (workspace ids or `"*"`) makes `sample_origin` mandatory for those uploads. Upstream lineage of any object now reaches its uploads. Provenance endpoints show who uploaded (subject, team) and the sample origin only to admins and to the uploader; everyone else sees the channel, time, file name and origin node. Needs the Postgres provenance store; SQLite edge nodes record nothing here (tests `ingest_node` with `FERRUM_TEST_DATABASE_URL`, `ingest_provenance`).
- **USB import on the hub (A8).** `POST /api/v1/sync/import` (`ferrum:sync_operator` or admin) reads a bundle from `ferrum sync export`: every object passes the normal upload path with its manifest SHA-256 checked on the plaintext (Crypt4GH objects opened with the hub key), gets an ingest node `usb_import` with its `origin` and a residency entry `sneakernet_imported`. A mismatching object is reported and skipped; the rest import. A field node writes the bundle over HTTP with `GET /api/v1/sync/export` (`ferrum:sync_operator` or admin; Crypt4GH objects re-wrapped for the pinned `[sync] hub_public_key`; residency `sneakernet_exported`), so a board without the CLI can fill the stick. See `docs/FIELD-SYNC-QUEUE.md`.

### Changed

- **Pins: published v0.5.9 images.** Demo Compose `:v0.5.9-full-infra` and UI `:v0.5.9` by digest, Helm chart 0.5.9, `.env.example` `FERRUM_VERSION=v0.5.9`, BUILDING-BLOCKS examples.

## [0.5.9] - 2026-12-21

Tag `v0.5.9`. Content check at ingest (Q1): an upload that is not what its name or MIME type says is recorded, held for an admin or refused, as `[ingest] content_check` decides (default `warn`, which stores as before). Fixes: ONT uploads show their SHA-256 in DRS; Outbreak Mode no longer makes pathogen data private for readers who are not emergency recipients. No migration; a v0.5.8 database opens unchanged.

Operator note: under the default `warn`, an object whose content did not match its name gets no htsget readiness flag. Run `GET /api/v1/drs/objects/{id}/content-check` to see why.

### Added

- **Content check at ingest (Q1).** Uploads are checked against their declared format (file name or MIME type) before they are stored or encrypted: FASTQ, FASTA, SAM, BAM, CRAM, VCF, BCF, BED and their indexes are recognized by magic bytes and first records, inside gzip/BGZF too, and an MP3, PDF or foreign Crypt4GH container named as a genomic file is named as such. New `[ingest] content_check = off | warn | quarantine | reject` (default `warn`: store and record the finding). `quarantine` withholds the bytes from non-admins until `POST /api/v1/drs/objects/{id}/content-check/release`; `reject` answers 422 `content_check_failed`. The result is in the ingest response and at `GET /api/v1/drs/objects/{id}/content-check`. The htsget readiness flag is now set only when the content checked out. See `docs/INGEST-LAB-KIT.md#content-check-at-ingest` (tests `content_check`, `ingest_content_check`).

### Fixed

- **Outbreak Mode made pathogen data private.** With `[outbreak] enabled = true`, every DRS byte read of a pathogen object without a token was refused ("authentication required for outbreak-controlled pathogen data"), whether or not a policy was active, so public isolates stopped being public. Outbreak Mode now restricts only its emergency recipients; anonymous and non-recipient readers are left to the other access rules (test `outbreak_download`).
- **ONT ingest kept checksums hidden.** `POST /api/v1/ingest/ont` set the checksum status to `pending` but never started the checksum job, so the status stayed pending and DRS answered every such object without checksums. It now starts the same job as a plain upload; the status ends `computed` and DRS shows the SHA-256 (test `ont_ingest_checksum`).

### Changed

- **docs/COMPLIANCE.md** now states that uploads are encrypted by default (ADR-041) and what the provenance graph records (derived objects and WES runs, with the uploader on every upload) instead of "every processing step".
- **Pins: published v0.5.8 images.** Demo Compose `:v0.5.8-full-infra` and UI `:v0.5.8` by digest, Helm chart 0.5.8, `.env.example` `FERRUM_VERSION=v0.5.8`, BUILDING-BLOCKS examples.

## [0.5.8] - 2026-12-21

Tag `v0.5.8`. Beacon v2 interop: federated queries send `start`/`end` as the arrays Beacon v2 defines, so non-Ferrum Beacons such as Progenetix (bycon) answer; `variantType` and bracket queries reach the peers; a peer can be kept out of filtered queries. No migration; a v0.5.7 database opens unchanged.

Operator note: a v0.5.8 node asks a pre-v0.5.8 Ferrum peer once more in the old shape when the peer refuses arrays (this release only). Upgrade federated peers within the next release.

### Fixed

- **Beacon v2 interop of `start`/`end`.** Federated queries sent `start` and `end` as single integers; Beacon v2 `genomicVariations/requestParameters` defines them as arrays of one or two integers, and Beacons such as bycon (Progenetix) answered HTTP 500. Peers now get arrays, unset parameters are left out, and for one release a peer that refuses the array form with 400/422 is asked once more in the old form. `POST /g_variants` takes both forms; `GET /g_variants` and `/api/v1/beacon/federated/g_variants` take the bracket `start=a,b`.

### Added

- **`variantType` in Beacon queries.** `POST`/`GET /g_variants` and the federated query accept `variantType` and forward it to peers. Locally it is matched against the stored variant type (the VCF index stores `SNV`), so a node with only sequence variants answers 0 for a copy-number query rather than ignoring the type.
- **Peer option `forward_filters`.** With `forward_filters = false`, filtered (pathogen and sample) queries skip the peer, and `info.federation.peerResults` lists it with `skipped` instead of an error. See `docs/FEDERATION.md`.

### Changed

- **Pins: published v0.5.7 images.** Demo Compose `:v0.5.7-full-infra` and UI `:v0.5.7` by digest, Helm chart 0.5.7, `.env.example` `FERRUM_VERSION=v0.5.7`, BUILDING-BLOCKS examples.

## [0.5.7] - 2026-12-20

Tag `v0.5.7`. Residency proof (R1): per-object proof from the hash-chained residency log, with the node's declared jurisdiction, and in-node compute reads that are logged as staying on the node. No migration; a v0.5.6 database opens unchanged.

### Added

- **Residency proof (R1).** `GET /api/v1/audit/residency/proof?drs_id=` lists every residency event for one object with the chain check, the count of events where its bytes left the node, and the node's declared `[audit] jurisdiction` and `node_name`; no requester, no client address; bearer required when `require_auth` is on. Reads by an in-node compute reader (execution gate, TES worker) that send `X-Ferrum-Compute-Run` and the token from `[audit] compute_token_env` are logged as `compute_input_read` with `data_left_node = false` instead of `data_downloaded`. See `docs/DATA-RESIDENCY-AUDIT.md`.

### Changed

- **Pins: published v0.5.6 images.** Demo Compose `:v0.5.6-full-infra` and UI `:v0.5.6` by digest, Helm chart 0.5.6, `.env.example` `FERRUM_VERSION=v0.5.6`, BUILDING-BLOCKS examples.

## [0.5.6] - 2026-12-20

Tag `v0.5.6`. Edge-to-hub sync works end to end (F5): `ferrum sync push` sends large uploads in chunks and resumes at the byte where a push stopped, the hub stores the sample metadata it is sent and answers 409 instead of merging when a sample exists there with other metadata, and every push lands in the residency audit chain; a CI job proves it with two gateways and a cut connection. The UI gains a pathogen search card, and federated Beacon queries carry the sample filters to the peers through the new `POST /api/v1/beacon/federated/g_variants` (F1).

Operator note: no new migration; a v0.5.5 database opens unchanged. Hubs that receive pushes from v0.5.6 edges should run v0.5.6 too: an older hub ignores the metadata and never answers 409.

### Added

- **Edge → hub sync, end to end (F5).** `ferrum sync push` sends uploads above `[sync] chunked_threshold_bytes` (default 8 MiB) in chunks and records every chunk the hub acknowledged; after a broken link the next push continues from that byte instead of starting over. The re-wrapped (hub-key) copy of an encrypted object waits in `<objects>/.sync-staging/` until the item completes, so a resumed push sends the rest of the same file. A sample's ferrum-meta submission travels with the object: the hub stores and links it, and refuses (409) a sample it already holds with other metadata, before any byte is stored, instead of merging. `deploy/scripts/ci-sync-e2e.sh` (CI job `sync-e2e`) runs two gateways and a proxy that cuts the link and proves the push, the 409, the resume, idempotence and the edge residency chain.
- **Ingest uploads take sample metadata.** `/api/v1/ingest/upload` and `/upload/chunk` accept `ferrum_meta` (JSON or YAML), `metadata_ref` and `metadata_conflict=reject`; the response carries the linked `metadata_ref`. A finished chunked upload is recorded under its `client_request_id`, so a retry as one multipart upload returns the same object.
- **Pathogen search in the UI (F1).** The Beacon page has a pathogen search card: organism from `/filtering_terms`, serotype, resistance gene, collection date range, country, host and sample type, answered as a count on this node or across the federation peers, with each peer's count or error listed. `POST /api/v1/beacon/federated/g_variants` takes the Beacon POST body, so the sample filters, which a GET cannot carry, now reach the peers. `info.federation` names `local` and `peerResults` under every aggregation strategy, not only `local_first`.

### Fixed

- **`sync push` sent metadata the hub dropped.** The hub's upload routes ignored `ferrum_meta`, so pushed samples arrived without metadata and the documented 409 for a duplicate sample never happened.
- **A failed chunked push lost its progress.** The queue never recorded chunk progress and a failure reset it, so a resume always started at byte 0.
- **`ferrum` CLI errors** were all labelled "ferrum mii validate runtime error"; they now read `ferrum: <message>`.

### Changed

- **Pins: published v0.5.5 images.** Helm chart 0.5.5 (`v0.5.5-full-infra`), `deploy/.env.example` and the demo compose (`v0.5.5-full-infra@sha256:e2c24456…`, UI `v0.5.5@sha256:45dd1f29…`). The tag published all eleven variants, the five single-standard images among them (`-trs@sha256:c0b15233…`, `-beacon@sha256:7b7cb432…`, `-htsget@sha256:7072027b…`, `-wes@sha256:e25ce2e5…`, `-tes@sha256:348bba43…`); only the `full` job moved `latest`.

## [0.5.5] - 2026-12-20

Tag `v0.5.5`. Ferrum becomes a set of building blocks (ADR-044): one gateway image per GA4GH standard (`:v0.5.5-trs`, `-beacon`, `-htsget`, `-wes`, `-tes`), each proved in CI to carry only its standard and answer 404 on the others; `docs/BUILDING-BLOCKS.md` shows how to run one on its own. Pathogen samples carry their collection date, country, host and sample type, and the Beacon filters on them (F1). `ghcr.io/synapticfour/ferrum:latest` is the full image again.

Operator note: v0.5.5 adds the shared migration `20261219000001_pathogen_sample_metadata` (five nullable columns and two indexes on `pathogen_annotations`). It runs at start in a few milliseconds. A database migrated by v0.5.5 cannot be opened by v0.5.4 or older, so back up before upgrading if you may need to go back. Peers older than v0.5.5 refuse federated queries that carry the new sample filters (a peer error, not an unfiltered count).

### Added

- **One gateway profile per GA4GH standard (ADR-044).** `profile-trs`, `profile-beacon`, `profile-htsget`, `profile-wes` and `profile-tes` build a gateway with that standard alone and the shared layer (auth, Passports and visas, health, audit, metrics); every other product answers 404, and trs, beacon, wes and tes contain no DRS. A tag publishes them as `ghcr.io/synapticfour/ferrum:<tag>-<name>` (`wes` on the `runtime-compute` stage with Nextflow). Each is proved by `deploy/scripts/ci-profile.sh <name>` (dependency tree, routes, HelixTest for that standard, streaming memory where DRS is built in) in the new matrix job `profile-standard`. `docs/BUILDING-BLOCKS.md` describes the images, their settings and minimal Compose files.
- **`ferrum beacon-index`.** Loads a VCF into a Beacon dataset from the command line (`--dataset`, default `default`; `--assembly`; `--access-level public|registered|controlled`), for Beacon nodes without DRS upload. Built into every gateway with Beacon.

- **Pathogen sample metadata (F1).** `POST /api/v1/ingest/pathogen-annotations` takes `collection_date` (ISO day), `country` (ISO 3166-1 alpha-2), `host` / `host_taxon_id` and `sample_type`, normalized and validated (400 on malformed values; fields not sent keep their value). The pathogen Beacon filters on them with the new alphanumeric terms `collectionDate` (`=`, `>=`, `>`, `<=`, `<`), `country`, `host` (name or `NCBITaxon:<id>`) and `sampleType`, listed at `/filtering_terms` and forwarded to federation peers. Tested on SQLite and Postgres.
- **Shared-table migrations.** `ferrum-core/shared-migrations/{postgres,sqlite}` holds migrations after the v0.5.3 baseline for tables several crates use; it runs right after the baseline in the gateway and in every standalone binary (`ferrum_core::migrate::run_shared_migrations`). First entry: `20261219000001_pathogen_sample_metadata` (five nullable columns and two indexes on `pathogen_annotations`). `ci-migrations.sh` checks the set; the upgrade test covers it on SQLite and Postgres.

### Changed

- **DRS is a gateway feature (`drs`).** `ferrum-drs`, `ferrum-drs-ext`, `ferrum-drs-policy` and `ferrum-sync` are optional dependencies of `ferrum-gateway`; `htsget` and the new `drs-beacon` (DRS x Beacon VCF indexing, formerly part of `beacon`) imply `drs`. `drs`, `edge`, `compute` and `full` keep their contents. The Crypt4GH API (`/api/v1/crypt4gh`) is mounted only with `drs`. `ferrum-mobile` and the Android build enable `drs-beacon` explicitly.
- **Pins: published v0.5.4 images.** Helm chart 0.5.4 (`v0.5.4-full-infra`), `deploy/.env.example` and the demo compose (`v0.5.4-full-infra@sha256:fbf781fd…`, UI `v0.5.4@sha256:e5618fa5…`). Other variants of this tag: `compute` `sha256:98d198bf…`, `drs` `sha256:ae4bd2b5…`, `edge` `sha256:b9000b83…`, `edge-infra` `sha256:ece78a31…`, `full` `sha256:1489a14e…`. BRA v0.2.19 stays on `v0.5.3-compute` until its next release.

### Security

- **Quickstart publishes on 127.0.0.1.** `deploy/docker-compose.yml` and the ga4gh-infra overlay publish their ports on `${FERRUM_PUBLISH_ADDR:-127.0.0.1}` instead of all addresses. `make demo` runs `deploy/scripts/quickstart-preflight.sh` first: with any non-loopback `FERRUM_PUBLISH_ADDR` it refuses to start unless `FERRUM_AUTH__REQUIRE_AUTH=true` and `POSTGRES_PASSWORD`, `S3_SECRET_KEY` and `KEYCLOAK_ADMIN_PASSWORD` differ from the development defaults. Local use keeps the development defaults, so existing volumes keep working. The TES stack (`make up-tes`) still publishes on all addresses by default, because its task containers reach the gateway through `host.docker.internal`.
- **crypt4gh-rs bump workflow pinned to a commit.** `.github/workflows/crypt4gh-rs-bump.yml` calls the reusable workflow at a fixed commit instead of `@main`; that job runs with `contents: write`. The pin is crypt4gh-rs `17635da1…` (crypt4gh-rs#23), from which the reusable workflow also fetches its script from its own commit (`job.workflow_sha`) instead of `main`, so the pin covers the script too.

### Documentation

- **`LICENSING-HISTORY.md` names the commits.** Last BUSL-1.1 release `v0.3.10` (`0bc901bf…`), relicensing commit `1642a36f…`, first Apache-2.0 release `v0.3.11` (`4a558d7a…`), each with the sha256 of its `LICENSE`, and a note that `main` starts at `93787c4e…` (`v0.3.26`).
- **CI comments match the triggers.** CI runs on `workflow_dispatch` only; comments that still spoke of PR and main-push runs are corrected, and the `on:` block says that `rust-toolchain.toml` pins 1.100.0.

### Fixed

- **`ghcr.io/synapticfour/ferrum:latest` is the full image again.** A release tag let docker/metadata-action add `latest` to every variant (its `latest=auto` flavour), so after v0.5.4 `latest` pointed at whichever of the six variants was published last. `ghcr.yml` turns the automatic tag off; `latest` is set only for the `full` image of a `v*` tag (or a dispatch from `main`), and `ferrum-ui:latest` follows the same rule. The next release puts `latest` back on `full`.

## [0.5.4] - 2026-12-19

Tag `v0.5.4`. ADR-043 phase 3 is complete: every GA4GH standard crate depends only on `ferrum-core` (plus storage and Crypt4GH), `ferrum-core` holds only the shared base and the hook traits, every feature across standards is its own crate behind a hook, and migrations go into the crate that owns the tables after a frozen baseline. CI proves all of it (`ci-pure-crates.sh`, `ci-migrations.sh`, the three profile lanes). Feature work resumes.

No route, behaviour or published OpenAPI change. Databases from v0.5.3 open unchanged. Library changes for crate users are listed in the entries below (types moved to `ferrum-audit`, `ferrum-power`, `ferrum-outbreak`, `ferrum-provenance`, `ferrum-access`, `ferrum-ops`; standard crates take hook traits). Operator note: once a later release adds crate migrations, v0.5.3 and older cannot open that database.

- **ADR-043 phase 3: migrations per crate.** The migrations up to v0.5.3 are a frozen baseline (`ferrum-core/migrations` for Postgres, `ferrum-embed/migrations` for SQLite), unchanged byte for byte so existing databases keep their checksums. New migrations go into the crate that owns the tables (`<crate>/migrations/{postgres,sqlite}`; 15 crates have the directories and a `migrations()` function). The gateway runs the baseline, then the sets of the crates it was built with (`ferrum_gateway::crate_migration_sets()`); `ferrum migrate` does the same for the crates the CLI links. All migrators share `_sqlx_migrations` and run with `ignore_missing` (new `ferrum_core::migrate`). Upgrade test `crates/ferrum-gateway/tests/migrations_upgrade.rs`: a database migrated as v0.5.3 did starts unchanged, a crate migration runs after the baseline, and the baseline still starts afterwards (SQLite always, Postgres with `FERRUM_TEST_PG_URL`). New CI step `deploy/scripts/ci-migrations.sh`: baseline checksum, versions after the baseline, unique across crates, both dialects. Operator note: a database that a later Ferrum migrated with crate migrations cannot be opened by v0.5.3 or older (they run the baseline strictly).
- **ADR-043 phase 3: field operations leave `ferrum-core`; core is down to ADR-043's list.** New crate `ferrum-ops` (SQLite backup and restore, local integrity checks; `ferrum backup`/`restore` and the startup checksum check). `OperationsConfig` stays in core's config and `PlaintextOpener` becomes a core hook. `ferrum_core::partial_path` and `durable_publish` are public. `ci-pure-crates.sh` now also fails when `ferrum-core` gets a module outside ADR-043's list.
- **ADR-043 phase 3: workspace roles, ADS and Solum consent leave `ferrum-core`; WES gets a run access hook.** New crate `ferrum-access` (workspace role queries, `AdsIntrospectClient`, `SolumConsentClient`, used by DRS policy, cohorts and the gateway) and `WesAccess`, which implements the new core hook `RunAccessPolicy` (workspace member/editor, ADS resource access and Solum consent on `POST /runs`). WES no longer calls workspace tables, ADS or Solum itself; the gateway registers `WesAccess` with the same pool and clients as before, and the 403 messages are unchanged. Library change: `ferrum_wes::routers` takes `Option<Arc<dyn RunAccessPolicy>>` instead of the ADS and Solum clients.
- **ADR-043 phase 3: the provenance store leaves `ferrum-core`.** New crate `ferrum-provenance` (Postgres store, built with the gateway's `postgres` feature) implements the new core hook `Provenance`; DRS, DRS ext and WES hold `Arc<dyn Provenance>`. The graph types (`ProvenanceGraph`, nodes, edges) stay in core as the hook's vocabulary, so WES's provenance OpenAPI is unchanged.
- **ADR-043 phase 3: audit, power and Outbreak Mode leave `ferrum-core`.** New crates `ferrum-audit` (data-residency audit chain and denied-access audit, ADR-032), `ferrum-power` (power monitors, modes, background-work gate) and `ferrum-outbreak` (Outbreak Mode, ADR-015, and GISAID packaging). DRS and Beacon reach them only through new core hooks: `AuditSink` (residency events, with a fail-closed `append`), `DeniedAccessSink` (the auth middleware too), `BackgroundWork` and `EmergencyAccess`; `DeniedReason` and `RecipientIdentity` are core hook types. The gateway registers the same implementations as before, so behaviour is unchanged; `ferrum_power::node_background_gate()` is the node's one gate. `ferrum_core::durable_write` is public. Library change for crate users: import these types from the new crates; `ferrum_drs::AppState`'s `residency_audit`, `denied_audit` and `background_gate` and Beacon's `outbreak` and `residency_audit` take the hook traits.
- **Pins: published v0.5.3 images.** Helm chart 0.5.3 (`v0.5.3-full-infra`), `deploy/.env.example` and the demo compose (`v0.5.3-full-infra@sha256:f16842eb…`, UI `v0.5.3@sha256:1430d043…`). Other variants of this tag: `compute` `sha256:1c4b8607…` (BRA v0.2.19's base), `drs` `sha256:d11968e8…`, `edge` `sha256:fe311f0c…`, `edge-infra` `sha256:b4acfce4…`, `full` `sha256:efbb1738…`. `docs/COMPATIBILITY.md` names BRA v0.2.19.

## [0.5.3] - 2026-12-18

Tag `v0.5.3`. ADR-043 phase 3: the `compute` profile and image (DRS, WES, TES and TRS on Postgres, Nextflow in the container; BRA's workflow runtime), Beacon and htsget as pure standard crates, and the first modules out of `ferrum-core`. Update if you use WES: it now applies `allowed_workflow_sources` (before, every `workflow_url` was accepted), keeps `workflow_attachment` files and passes `workflow_params` to local Nextflow runs.

No route or published OpenAPI change. Library changes for crate users are listed below (Beacon and htsget constructors take hook objects; sync and Edge account functions moved to `ferrum-sync` and `ferrum-edge-accounts`). New image variant: `:v0.5.3-compute`.

- **ADR-043 phase 3: profile `compute`.** `--no-default-features --features profile-compute` builds DRS (as in `drs`) plus WES, TES and TRS on Postgres, without Beacon, htsget, federation, reference data, Passports, cohorts, workspaces, discovery or `/admin`. New image variant `compute` (Dockerfile target `runtime-compute`: Debian, OpenJDK 17, Nextflow 24.10.6 with pinned checksum, `FERRUM_WES_EXECUTOR=local`). New CI job `profile-compute`: dependency tree, routes, HelixTest DRS/WES/TES/TRS (NON-PILOT stubs), 256 MiB memory, and a real Nextflow run by WES. It is the runtime BRA standalone will use for WES.
- **WES does not depend on reference data any more.** The reference/population check on `POST /runs` is a run-submission hook (`ferrum_core::RunSubmitHooks`); the gateway registers it where reference data is built in, as before. A failing check is logged and skipped instead of failing the run. The published OpenAPI documents are unchanged.
- **Gateway: WES, TES, TRS, Passports, cohorts and workspaces follow their own features**, not `full`, and the Postgres connection follows the `postgres` feature. Before, `profile-drs` (which has `postgres`) fell back to SQLite when the config named Postgres.
- **`FERRUM_WES_EXECUTOR=local`:** WES runs workflows itself instead of sending them to TES.
- **Security: WES applies its workflow allowlist.** `[services.wes] allowed_workflow_sources` was never passed to WES, so every `workflow_url` was accepted. It is now, and `FERRUM_WES_ALLOWED_WORKFLOW_SOURCES` (comma-separated prefixes) sets it from the environment. With a list, `workflow_url` values with `..` path segments (also `%2e%2e`) are refused, because the check compares prefixes. Set a list wherever WES runs workflows itself (`FERRUM_WES_EXECUTOR=local`): those workflows run with the gateway's environment.
- **WES stores `workflow_attachment` files (WES 1.1).** With local executors they are written into the run directory before the engine starts (up to 32 files within the 64 MiB request cap; plain file names, not hidden, not Ferrum's own run files). Before, attachments were read and dropped. With TES they are still not passed on, and a warning is logged.
- **Fixed: WES's local Nextflow executor ignored `workflow_params`.** It passed `--params-file`, which Nextflow reads as a pipeline parameter named `params-file`; now `-params-file`. A `file:` `workflow_url` is passed to Nextflow as a path. The TES path was not affected.
- **ADR-043 phase 3: Beacon and htsget depend only on core.** Beacon gets reference data and peer federation through two new core hooks, `ReferenceLookup` (implemented by `ferrum-reference`'s registry) and `BeaconFederation` (`ferrum_federation::BeaconPeerFederation`); without them it answers locally and without `info.referenceGenome`, as the specification alone. htsget reads DRS objects through the core hook `ObjectCatalog`, which `ferrum-drs` implements for its repository. `BeaconQueryParams` moved to `ferrum-core` (re-exported by `ferrum-federation`), `PlaintextStorage` to `ferrum-crypt4gh` (re-exported as `ferrum_drs::plaintext_storage`). Behaviour, routes and the published OpenAPI documents are unchanged; edge and full compose the same crates as before. Library change for crate users: `ferrum_beacon::router_with_services` / `routers_with_services` take `Arc<dyn BeaconFederation>` and `Arc<dyn ReferenceLookup>`, and `HtsgetState.repo` is `Arc<dyn ObjectCatalog>`. New CI step `deploy/scripts/ci-pure-crates.sh` fails when DRS, Beacon, htsget, WES, TES or TRS depend on another Ferrum crate than core, storage and Crypt4GH.
- **ADR-043 phase 3: field sync and Edge operator accounts leave `ferrum-core`.** New crates `ferrum-sync` (sync queue, hub push with Crypt4GH re-wrap, sneakernet bundle; used by `/api/v1/sync` and `ferrum sync`) and `ferrum-edge-accounts` (`ferrum auth`). The hook trait `HubRewrap` and `resolve_objects_root` stay in core (`ferrum_core::HubRewrap`, `ferrum_core::resolve_objects_root`). Their tables are still created by the core migrations; per-crate migrators come in a later step. Library change for crate users: import the sync functions from `ferrum_sync` and the account functions from `ferrum_edge_accounts` instead of `ferrum_core`. No behaviour change.
- **Pins: published v0.5.2 images.** Helm chart 0.5.2 (`v0.5.2-full-infra`), `deploy/.env.example` and the demo compose (`v0.5.2-full-infra@sha256:3d1b6140…`, UI `v0.5.2@sha256:5627e35d…`). Other variants of this tag: `drs` `sha256:9784e098…`, `edge` `sha256:982a9257…`, `edge-infra` `sha256:2a9ea812…`, `full` `sha256:d4ce6bd5…`.
## [0.5.2] - 2026-12-18

Tag `v0.5.2`. ADR-043 phase 2 (`edge` as a profile with CI proofs), a Beacon fix for edge nodes, and the security releases of the companion projects. Update if you run the `edge` or `edge-infra` image with the storage path set only in the config file: uploaded VCFs were never indexed into Beacon (fixed below).

No breaking API change: routes and published OpenAPI documents are unchanged. Pins: ga4gh-infra 0.2.17 (security release, breaking for infra operators; see its CHANGELOG), HelixTest v0.2.3, Solum v0.1.5, HELIOS v0.1.4. Helm, `deploy/.env.example` and the demo compose keep v0.5.1 until the image workflow publishes this tag.

- **ga4gh-infra 0.2.17** (`d7aebc9`), a security release, in `VERSIONS.lock`, and `ga4gh-clearinghouse` (feature `external-auth`) from the same tag instead of 0.2.13. Ferrum's Passport check already asked the broker's revocation list; the crate update brings the fixes since 0.2.13. The infra stack itself changes for operators: a config without `environment` now counts as `prod` and refuses development secrets, signing keys from infra's git history are refused everywhere, and with several IdPs subjects are scoped to their IdP (see ga4gh-infra's CHANGELOG). The configs in `deploy/configs/ga4gh-infra/` already name `environment = "development"`; `make up-pilot-local` generates fresh keys.
- **ADR-043 phase 2: `edge` is a profile.** The feature `profile-edge` (the existing name `edge` stays and builds the same binary and `-edge` image) passes the four profile proofs in the new CI job `profile-edge`: dependency tree, routes (DRS, Beacon, htsget, residency audit, reference data answer; WES, TES, TRS, Passports, cohorts, workspaces, `/admin` answer 404), HelixTest `--profile edge` on objects uploaded through `/api/v1/drs/ingest/file`, and the 256 MiB streaming memory test. `deploy/scripts/ci-profile.sh drs|edge` replaces the body of `ci-profile-drs.sh`. Fixtures on chr1 for HelixTest's Beacon and htsget checks are in `profiles/edge/fixtures/`.
- **Fixed: Beacon did not index uploaded VCFs when the storage root was set only in the config file.** The DRS x Beacon indexer looked for the file under `FERRUM_STORAGE__LOCAL_PATH` or `FERRUM_OBJECTS_DIR`, else `./data`, and marked the object `failed:local VCF not found`. It now uses the storage the gateway was configured with. Deployments that set one of those variables were not affected.
- **HelixTest pin: v0.2.3** (`1937fb9`), a security release of the conformance runner. API checks now fail when the target redirects to another host or port, and response bodies are capped. Only the pin changes; Ferrum itself is unchanged.
- **Pins: published v0.5.1 images and HelixTest v0.2.2.** Helm chart 0.5.1 (`v0.5.1-full-infra`), `deploy/.env.example` and the demo compose (`v0.5.1-full-infra@sha256:fd5898a8…`, UI `v0.5.1@sha256:23b3fb09…`). The `drs` image is `v0.5.1-drs@sha256:5dce43aa…`. HelixTest v0.2.2 (`6075fd7`) brings the edge fixture on `/api/v1/drs`, so the `profile-drs` CI job uses `HELIXTEST_REF` again.
## [0.5.1] - 2026-12-17

Tag `v0.5.1`. ADR-043 phase 1: the DRS profile and its image, ready for BRA standalone, plus security fixes. Update soon if you run Ferrum with its own `issuer`/JWKS: since v0.3.26 every signed-in request there got 401 (fixed below).

New:
- the `drs` image (`:v0.5.1-drs`);
- owner isolation (`[drs.isolation]`).

Inside:
- DRS is split into `ferrum-drs` (GA4GH spec and library), `ferrum-drs-ext` (Ferrum API) and `ferrum-drs-policy` (access rules), with hooks in `ferrum-core`.

Security:
- the object list honours access rules;
- `PUT`/`DELETE` need read access;
- an empty JWT secret no longer enables HS256.

No breaking API change: routes and published OpenAPI documents are unchanged except for the new `PUT /api/v1/drs/objects/{id}/owner`. Pins unchanged: Solum v0.1.4, ga4gh-infra 0.2.16, HelixTest v0.2.1 (the `profile-drs` CI job uses HelixTest `5517219` until v0.2.2). Helm, `deploy/.env.example` and the demo compose keep v0.5.0 until the image workflow publishes this tag.

- **ADR-043 phase 1, step 1: object-event hooks; DRS no longer depends on Beacon.** `ferrum-core` gets the first hook trait, `ObjectEvents` (`object_created`), and DRS calls the hooks registered in its state after ingest. Beacon indexing of new VCF objects moves from `ferrum_drs::pipeline_hooks` into the new crate `ferrum-drs-beacon` (`VcfBeaconIndexer`, `index_stored_vcf`), which the gateway registers as a hook and the CLI and the ADS publish path call directly. Behaviour is unchanged; `cargo tree -p ferrum-drs` no longer contains `ferrum-beacon`.
- **ADR-043 phase 1, step 2: new crate `ferrum-drs-ext`; `ferrum-drs` carries the GA4GH spec and the DRS library only.** Everything under `/api/v1/drs` moves to `ferrum-drs-ext`: ingest jobs and chunked uploads, ONT ingest, metadata store, field sync, the object list/write/provenance/bundle handlers and the ingest file/url/batch handlers, plus the combined OpenAPI document (`DrsApiDoc`, `EXT_OPERATIONS`) and `routers()`. `ferrum-drs` keeps the spec handlers, the upload, streaming and access engine as a library, and a new `spec_router()`; it no longer depends on `ferrum-ont` or `ferrum-meta-connect` (`cargo tree -p ferrum-drs`: core, crypt4gh, storage). Pure move: routes, responses and the published OpenAPI documents are unchanged.
- **ADR-043 phase 1, step 3: access checks become `AccessPolicy` hooks.** `ferrum-core` gets the second hook trait, `AccessPolicy` (`check_read` for metadata and bytes, `check_create` for objects bound to a workspace), with `AccessPolicies` checked in order (first refusal wins). `ferrum-drs` keeps only the generic rules (Passport for bytes, ADR-030) and calls the registered policies; its state no longer carries Outbreak, ADS or Solum clients. New crate `ferrum-drs-policy` holds the rules: dataset grant (Passport visa or ADS) and workspace membership, workspace editor for creates, Outbreak Mode download approval, Solum consent; the gateway registers them in the same order as before. The seven copies of the workspace-editor check in ingest and object creation now go through the hook. Fail closed: with no policy registered, objects bound to a dataset or workspace are refused, unbound objects are served as the DRS specification alone. No behaviour change in the gateway (same checks, messages, status codes and denial audit).
- **ADR-043 phase 1, step 4: gateway profile `drs`.** Beacon (with federation, reference data, the Outbreak and residency audit routes and DRS × Beacon VCF indexing) and htsget become gateway features `beacon` and `htsget`, both in `full` and `edge` (unchanged builds). New feature `profile-drs`: `cargo build -p ferrum-gateway --no-default-features --features profile-drs` builds DRS, the Ferrum DRS API, Crypt4GH and auth on SQLite or Postgres; its `cargo tree` has no Beacon, htsget, federation, reference, WES, TES or TRS. New CI job `profile-drs` in `ci.yml` (`deploy/scripts/ci-profile-drs.sh`) proves the profile on the release binary: dependency tree, routes (DRS answers, 14 other service paths answer 404), HelixTest DRS (profile `ga4gh-drs`, level 5), and a 256 MiB upload and download that raise the gateway's peak memory by a few MiB. `ferrum-mobile` and the Android slim build name `beacon,htsget` explicitly.
- **Fix: the gateway did not exit on SIGTERM when started with `FERRUM_CONFIG`.** The config hot-reload watcher blocked a runtime thread forever, and the runtime waits for those threads at exit, so `docker stop` and service managers had to kill the process. The watcher now stops once the server has shut down.
- **Hot-reload gate: a service the binary was not built with answers 404, not 503.** Before, with `FERRUM_CONFIG` set, paths of services missing from the build (for example WES on `edge`) answered `503 service disabled via hot-reload config`; they now reach the router and answer 404, as without a config file. Services that are built and switched off in the config still answer 503.
- **Image variant `drs` (ADR-043 step 5).** `FERRUM_VARIANT=drs` builds the gateway with `--no-default-features --features profile-drs`. `ghcr.yml` publishes it as `:<sha>-drs`, `:drs` and `:<tag>-drs`, and the dispatch default now includes it. BRA standalone uses this image as its DRS. All images now have an empty `/data` owned by the nonroot user, so a named volume there is writable without root or an init container.
- **Security fix: `GET /api/v1/drs/objects` listed objects the caller may not see.** Without `?workspace_id=`, the list returned every object, including workspace-private and dataset-bound ones (names, sizes, checksums, access methods), to any caller; `GET /objects/{id}` refused the same objects. The list now applies the same rules as `GET /objects/{id}` (dataset grant, workspace membership, Outbreak Mode, consent, fail-closed binding) and hides what the caller may not see, without writing a denial-audit entry per hidden row. `offset` and `limit` count visible objects. Object bytes were never exposed.
- **Fix: built-in OIDC/Passport validation refused every RS256 and ES256 token (since v0.3.26).** jsonwebtoken 12 rejects a validation whose allowed algorithms include one of another key family than the signing key, and Ferrum allowed `[RS256, ES256]` for every token. Every signed-in request to a Ferrum with its own `issuer` and JWKS (Keycloak, Entra, LS Login, `ferrum-passports`) got 401. The clearinghouse path (`mode = external`, ga4gh-infra) was not affected, which is why the demos stayed green. Passports and Visas are now checked with exactly the header's algorithm (still only RS256 or ES256). New regression tests with an RS256 test key.
- **ADR-043 step 5: owner isolation for DRS objects (`[drs.isolation]`).** Ferrum records who created each object (`owner_sub`, `owner_team`; migration `20261217000001_drs_object_owner`) on every create path: object create, ingest file/url/batch, chunked uploads, register, ONT. New policy `OwnerIsolationPolicy` with BRA's modes. In `user` mode a caller sees their own objects, in `team` mode their team's, `open` shows everything, and `off` (the default) changes nothing. The team comes from the token in BRA's order (AffiliationAndRole visa, configurable groups claim and prefix, organisation claim, else a team of one). In `user`/`team` mode creates need a signed-in caller, objects without an owner stay hidden, and admins see everything. The rule covers `GET /objects/{id}`, the byte paths and the catalog. `check_object_create` now runs the policies on every create, not only with `workspace_id`. Hook: `AccessPolicy::owner_team`. New admin endpoint `PUT /api/v1/drs/objects/{id}/owner` sets an object's owner, for imports from another DRS such as BRA standalone.
- **Security: an empty `FERRUM_AUTH__JWT_SECRET` no longer enables HS256.** Set but empty (for example `${VAR:-}` in Compose), the secret was used as an empty HMAC key, so anyone could sign tokens, including `ferrum:admin` scopes. Empty or blank now means no secret.
- **`PUT`/`DELETE /api/v1/drs/objects/{id}` need read access to the object.** Until now any signed-in caller could rename or delete any object, including workspace-private ones they cannot see. Now the same rules as `GET /objects/{id}` apply first (workspace, dataset, owner isolation).

## [0.5.0] - 2026-12-17

Tag `v0.5.0`. **Breaking:** the ADR-042 deprecated forms announced in v0.4.0 are removed (G7): Ferrum-only endpoints answer only under `/api/v1`, and the Beacon v0.4.x legacy forms and response fields are gone (details below). Clients that still call the old paths get 404 or 405. crypt4gh-rs v0.4.1-s4.4. Pins: Solum v0.1.4 (was v0.1.3), ga4gh-infra 0.2.16, HelixTest v0.2.1. Consumers checked before this release: BRA v0.2.17, Ferrum-GA4GH-Demo `68b1b5c`, HelixTest edge fixture, Lab Kit and Showcase use the new paths. Helm, `deploy/.env.example` and the demo compose keep the published v0.4.1 images until the image workflow publishes this tag.

- **Breaking: the ADR-042 deprecated forms are removed (G7).** The Ferrum-only endpoints answer only under `/api/v1/...`; their old places under `/ga4gh/...` (DRS list/writes, `stream`, `view`, `contents`, `provenance`, `ingest/*`; WES resume, logs, outputs, provenance, export, metrics, cost, cache, reconcile; TES demo output and `tasks/{id}/cancel`; TRS registration and non-standard descriptor forms; Beacon `POST /query` and `.../query`; the Crypt4GH service) now answer 404 or 405. Beacon: `federate=true` on `/ga4gh/beacon/v2/g_variants` is a local query (federated: `GET /api/v1/beacon/federated/g_variants`); the pathogen parameters `organism`, `amrGene`, `serotype`, `minQscore` and the filter id `PathoGenFilter` no longer select pathogen data (use Beacon filters, see `docs/GA4GH.md`); responses drop `meta.referenceGenome`, `meta.warnings`, `meta.peerResults` and `response.exists`/`response.count` (read `info.referenceGenome`, `info.federation`, `responseSummary`). Federated queries send filters only. Nothing answers with `Deprecation`/`Sunset` headers any more. The aliases were announced in v0.4.0 with Sunset 15 January 2027.
- **crypt4gh-rs v0.4.1-s4.4** (`9bd5460`, was s4.3). Fixes in the library, no Ferrum API change: `encrypt` reads the full input from sources that return short reads (pipes, sockets), low-order public keys are refused, every key is tried on each header packet, `rearrange` with several keys writes one packet per key, and malformed keys or ranges are errors instead of panics. Ferrum passes `None` for "whole input", so the new "empty span is an error" rule does not affect it.

- Helm (chart 0.4.1, tag `v0.4.1-full-infra`), `deploy/.env.example` and the demo compose use the published v0.4.1 images: gateway `v0.4.1-full-infra@sha256:3f0352acecb1ffd22a3e711c6c12d5961117332f1ccc49d6189aca03a50a62d7` and UI `v0.4.1@sha256:f39fcfac0389c3bb6bda3c79a8624b4352ff897dcc00c39f69371df283c0541c`, multi-arch indexes from image workflow 49624829243.

## [0.4.1] - 2026-12-15

Tag `v0.4.1`. Beacon dataset access levels (F11), uploads and downloads that stream with memory independent of the file size, Beacon request bodies as in the spec, and Outbreak emergency recipients by verified affiliation. Bodies read into memory are capped at 64 MiB (was 1 GiB); file uploads are capped by `ingest.max_upload_bytes`. Migration `20261216000001_beacon_dataset_access` (existing datasets stay public). Pins as v0.4.0: ga4gh-infra 0.2.16, HelixTest v0.2.1, Solum v0.1.3. Helm, `deploy/.env.example` and the demo compose keep the published v0.4.0 images until the image workflow publishes this tag.

- **Downloads stream as well.** The zstd download of small plaintext objects is compressed while it is sent instead of read whole; WES `stdout`, `stderr` and output files are sent in pieces with their length instead of read whole; the optional OpenDAL backend reads, range-reads and writes files in pieces. `POST /ga4gh/wes/v1/runs` refuses bodies over 64 MiB instead of collecting any size into memory. The gateway-wide limit for bodies read into memory (JSON, small forms) drops from 1 GiB to 64 MiB; file uploads are not affected (they stream and are capped by `ingest.max_upload_bytes`). The memory test now also downloads 256 MiB, plaintext and Crypt4GH, and checks peak memory grows by less than 64 MiB.
- **Outbreak emergency recipients by verified affiliation.** A domain in `emergency_recipients` now also matches an `AffiliationAndRole` visa or broker group `role@<domain>` (or a subdomain), so partners who sign in through a shared broker can be named by institution. Before, only the token issuer counted, and every user of one broker had the same issuer. A `sub` matches only an exact entry, never a domain. Download approvals may name the configured recipient or the requester's identity.
- **Beacon POST bodies as in the spec.** `query.requestParameters` is optional (a body with only `filters` answered 422), `meta` and `query` may be left out, and `requestedGranularity` is read from `query` as Beacon v2 defines it (from `requestParameters` too, as before).
- **Uploads stream: memory use no longer grows with the file size.** `POST /api/v1/drs/ingest/file` read the whole file into memory and kept it about three times over (a 200 MB upload peaked at about 590 MB RSS on the v0.4.0 edge binary). It now streams the file to a temporary file while it arrives, like `/api/v1/ingest/upload`, and stores it from there; Crypt4GH encryption already streamed. Batch ingest of a storage path copies through a temporary file instead of memory. The streaming upload routes (`/api/v1/drs/ingest/file`, `/api/v1/ingest/upload`, `/upload/chunk`, `/ont`) no longer carry the 1 GiB body limit; `ingest.max_upload_bytes` is the cap (default 1 GiB, raise it for larger files). Text fields of those forms are capped at 1 MiB each. Anonymous uploads are refused before the body is read. The `ferrum` CLI (`ingest watch`, reference bundles) streams files from disk instead of reading them whole. A test checks that a 256 MiB upload, plaintext and Crypt4GH, raises peak memory by less than 64 MiB.
- **Beacon dataset access levels (F11).** Each Beacon dataset is `public` (default, as before), `registered` (any signed-in user) or `controlled` (a `ControlledAccessGrants` visa for the dataset id, a Ferrum admin, or an emergency recipient under an active Outbreak Mode policy for the queried organism). Pathogen answers count only annotations the requester may see; annotations without a dataset stay public. Admins list and set levels with `GET /api/v1/beacon/datasets` and `PUT /api/v1/beacon/datasets/{id}/access`. `/configuration` reports the levels in use as `securityLevels`. Outbreak Mode emergency access now opens something: before, every pathogen annotation was public, so the emergency check only wrote the audit entry. Migration `20261216000001_beacon_dataset_access` adds `beacon_datasets.access_level`.
- Helm (`values.yaml` tag, chart `version`/`appVersion`), `deploy/.env.example` and the demo compose use the published v0.4.0 images: gateway `v0.4.0-full-infra@sha256:65994db4aa80a6b420482026f8a47d1df8ed104812268867de437b112e76ae12` and UI `v0.4.0@sha256:727151a86c95b621d76cd7b1cb08577af4ebd615a6e0c412f43a92c085542aae`, multi-arch indexes from image workflow 49571296737.

## [0.4.0] - 2026-12-15

Tag `v0.4.0`. GA4GH paths now carry only the specification (ADR-042): Ferrum-only endpoints moved to `/api/v1/...`. The old paths still answer in this release as deprecated aliases (`Deprecation`, `Sunset: Fri, 15 Jan 2027`, `Link: rel="successor-version"`) and are removed in the next release. Switch clients to the path in the `Link` header. Also: Beacon v2 framework endpoints and spec filters, Outbreak Mode read API, checksums at object creation, one OpenAPI document per GA4GH product. Two security fixes: emergency recipients and Outbreak organisms no longer match by substring; check `emergency_recipients` and outbreak policies that relied on partial strings. Pins ga4gh-infra `ga4gh-infra-v0.2.16`, HelixTest v0.2.1 (GA4GH-only checks) and Solum v0.1.3. Helm, `deploy/.env.example` and the demo compose keep the published v0.3.25 images until the image workflow publishes this tag.

- **OpenAPI split by GA4GH product (G6, ADR-042).** `make openapi` now writes `docs/openapi/ga4gh-{drs,wes,tes,trs,beacon,htsget}.openapi.json` (only the operations each specification defines), `ferrum-api.openapi.json` (every Ferrum-only operation, at its `/api/v1/...` path) and `ferrum.openapi.json` (both merged). Before, the dump listed Ferrum-only operations such as DRS ingest and `PUT /objects/{id}` under `/ga4gh/drs/v1`, where they are no longer served. The runtime `/ga4gh/<product>/<version>/openapi.json` and Swagger UI now show the GA4GH part only. `ferrum-openapi [--check] [DIR]` takes the directory (a file path still works).
- **TRS descriptor documented at the spec path.** The OpenAPI listed `GET /tools/{id}/versions/{version_id}/descriptor/{type}` (a Ferrum alias); it now lists the TRS path `…/{type}/descriptor`, which Ferrum already served.
- **Outbreak Mode read API (F12).** `GET /api/v1/outbreak/policies`, `/activations`, `/approvals` and `/audit` show configured policies with their activation, the activation history, download approvals and the append-only `outbreak_audit` trail (newest first, `before_id` paging). Same role as activation (`outbreak_activator` or admin).
- **Security fix: emergency recipients no longer match by substring.** `emergency_recipients = ["who.int"]` matched any issuer that contained the text, for example `https://who.int.attacker.example` or `https://attacker.example/?who.int`, which then got emergency Beacon access while a policy was active. A domain now matches only the issuer URL's host or a subdomain of it; other entries must be equal to the issuer or `sub`. Check `emergency_recipients` that relied on partial strings.
- **`ferrum-checks --suite outbreak` uses the real request fields** (`policy`, `activated_by`; `policy`, `reason`), checks the new read API, and needs `--outbreak-policy`; before, it sent field names the API rejects.
- **DRS objects have a checksum from the moment they exist (G9).** Uploads (`/api/v1/drs/ingest/file`, the streamed upload, Lab Kit `/api/v1/ingest/upload` and ONT, batch paths) compute the plaintext SHA-256 before the object is created and return it in the upload response. Before, `checksums` stayed empty until the background job finished, which DRS does not allow (at least one checksum). The background job still adds SHA-512 and MD5. A `sha-256` given by the client is compared against the same digest instead of a second read. URL-registered objects (`kind: url`) still have no checksum until their bytes are known.
- **HelixTest v0.2.1 pinned** (`a40d150`): its Beacon checks use `POST /g_variants` (Beacon v2) instead of the Ferrum-only `/query`.
- **Federated Beacon query moves to `GET /api/v1/beacon/federated/g_variants` (ADR-042).** `federate=true` was a Ferrum parameter on the Beacon path `GET /ga4gh/beacon/v2/g_variants`. It still works in this release, with `Deprecation`/`Sunset` headers and a notice in `info.deprecations`; the next release removes it. The UI Beacon explorer, `ferrum-checks`, the field-sync CI and the federation-edge demo use the new path (the demo also reads `responseSummary` and `info.federation`).
- **Beacon v2 framework conformance (ADR-042, G8).** `GET /`, `/info` return a `beaconInfoResponse` (`meta.beaconId`/`apiVersion`/`returnedSchemas`, `response.id`/`name`/`apiVersion`/`environment`/`organization`); new `/configuration` and `/entry_types`; `/map` is a `beaconMapResponse` with the `genomicVariant` endpoint set; `service-info` is GA4GH service-info (`type`, `organization`, `environment`) without the Beacon `meta`. POST queries go to the entry-type paths (`POST /g_variants`, `/individuals`, `/biosamples`), as Beacon v2 specifies. `POST /query` and the `.../query` forms move to `/api/v1/beacon` and answer as deprecated aliases under `/ga4gh/beacon/v2`. Federation results also appear in `info.federation` (the `meta.warnings` / `meta.peerResults` copies stay for this release); federated queries POST to a peer's `g_variants` and fall back to `g_variants/query` for peers that have not upgraded. New `FERRUM_BEACON_ENVIRONMENT` sets `environment` and `productionStatus`. **Behaviour change:** `/info` no longer has top-level `id`/`name`/`api_version`; read `response.id`, `response.name`, `response.apiVersion`.
- **Ferrum's own clients use the `/api/v1` paths (ADR-042, G5).** The UI, `ferrum` CLI (`meta export`), CI and demo scripts, UI-parity suites, the federation-edge demo and the docs call `/api/v1/drs|wes|trs/...` for Ferrum-only endpoints and the spec TRS descriptor form `.../{type}/descriptor`; the Beacon explorer reads `responseSummary.exists`. The edge-mode test still exercises one deprecated alias on purpose. The OpenAPI dump lists the Crypt4GH service under `/api/v1/crypt4gh`. Also fixed: the UI's TES health tile asked the WES service-info.
- **HelixTest v0.2.0 pinned** (`c960b61`). GA4GH-only checks; its htsget checks accept the ticket URLs Ferrum now issues (`/api/v1/drs/...`), which v0.1.8 rejected. `docs/COMPATIBILITY.md` also corrects the crypt4gh-rs pin to v0.4.1-s4.3.
- **`ferrum-checks`: `crypt4gh` and `infra` suites, `passport` command (ADR-042).** `crypt4gh` checks that DRS delivery with `X-Crypt4GH-Public-Key` is re-wrapped for the client key and that the node-decrypted stream matches; `infra` signs in at the ga4gh-infra broker (mock IdP) and reads a DRS object with the Passport; `ferrum-checks passport` prints that Passport. Both moved from HelixTest, which keeps only GA4GH checks: re-wrap on delivery and the broker sign-in flow are not GA4GH specifications. The ferrum+infra workflow runs `ferrum-checks --suite infra` and hands the Passport to HelixTest as `HELIXTEST_PASSPORT`.
- **New `tools/ferrum-checks` (ADR-042).** Black-box checks of Ferrum-only endpoints, versioned with the API: `references`, `ont` (ONT ingest, `ont_metrics`, Beacon organism filter), `outbreak` (activate/deactivate, residency audit chain) and `federation`. They replace the Ferrum-only parts of HelixTest `--mode ferrum-africa`, which keeps only GA4GH checks. The MinION watch-folder chain and the Africa conformance workflow run `ferrum-checks` instead of HelixTest `--africa-profile ont`. Docs: `tools/ferrum-checks/README.md`, `docs/HELIXTEST-INTEGRATION.md`.
- **Pathogen Beacon queries use Beacon v2 filters (ADR-042).** `NCBITaxon:<id>` is an ontology filter (also GET `filters=`), and `organism`, `amrGene`, `serotype` (`=`) and `qScore` (`>=`, `>`) are alphanumeric filters. New `GET /ga4gh/beacon/v2/filtering_terms` lists them, with one `ontologyTerm` per stored taxon. Responses now carry `responseSummary.numTotalResults` for counts and `info.referenceGenome`. The old `organism`/`amrGene`/`serotype`/`minQscore` parameters and the `PathoGenFilter` id still work in this release, answered with `Deprecation`/`Sunset` headers and a notice in `info.deprecations`; `meta.referenceGenome` and `response.exists`/`response.count` stay for this release too. `service-info` and `/info` no longer advertise the non-standard `PathoGenFilter`. An organism given as a taxon id resolves to the stored name for Outbreak Mode emergency access and the reference genome. Federated queries send the filters plus the old fields, and read peers' `responseSummary` first.
- **Ferrum-only endpoints move to `/api/v1` (ADR-042, first of two releases).** `/ga4gh/<product>/<version>` now carries only what the GA4GH specification defines. The DRS object list and writes, `stream`, `view`, `contents`, `provenance` and `ingest/*` move to `/api/v1/drs`; WES resume, log files, output files, provenance, RO-Crate export, metrics, cost, cache and stale-run reconcile to `/api/v1/wes`; the TES demo output and `tasks/{id}/cancel` to `/api/v1/tes`; TRS tool registration and the non-standard descriptor forms to `/api/v1/trs`; the Crypt4GH service to `/api/v1/crypt4gh`. The old paths still work in this release and answer with `Deprecation`, `Sunset: Fri, 15 Jan 2027 00:00:00 GMT` and a `Link` to the new path; the gateway logs one warning per route. The next release removes them. DRS access URLs for re-wrap, htsget tickets and WES run-log `stdout`/`stderr` now point at the new paths, and WES tool auto-registration maps a TRS base of `…/ga4gh/trs/v2` to `…/api/v1/trs`. Mapping table: `docs/GA4GH.md`.
- **TES: `POST /ga4gh/tes/v1/tasks/{id}:cancel` works.** TES 1.1 cancels a task with this path; Ferrum only answered `POST …/tasks/{id}/cancel`, so spec clients could not cancel. The spec path answers the spec's empty `CancelTaskResponse`.
- **ADR-042: GA4GH paths carry only the specification.** Ferrum-only endpoints move from `/ga4gh/…` to `/api/v1/…` over two releases: the next release adds the new paths and marks the old ones with `Deprecation`, `Sunset` and `Link` headers, the release after removes them. Beacon pathogen queries move to Beacon filters with ontology CURIEs. Checks of Ferrum-only endpoints move from HelixTest to `tools/ferrum-checks`. No behaviour change in this entry; see `DECISIONS.md`.
- **Organism names match across spellings; NCBI Taxonomy IDs.** `Vibrio cholerae`, `Vibrio_cholerae` and `vibrio  CHOLERAE` are one organism. Pathogen annotations store the name with underscores as spaces and whitespace collapsed (case kept, so `SARS-CoV-2` stays). Beacon pathogen filters compare names without regard to case, and an `organism` filter of `NCBITaxon:666`, `taxid:666` or `666` matches the new `taxon_id` field, which `POST /api/v1/ingest/pathogen-annotations` accepts. Migration `20261215000001_pathogen_organism_normalize` adds `taxon_id` and rewrites stored names.
- **Behaviour change: Outbreak Mode no longer matches organisms by substring.** A policy for `Vibrio cholerae` used to cover `Vibrio parahaemolyticus` and any name containing the policy text, and an empty name matched every policy. Policies, emergency Beacon access, the download hold and the GISAID package now need the same organism after normalization. Check `trigger_pathogen` in `[outbreak]` policies that relied on partial names.

- **Pathogen annotations through the API.** New `POST /api/v1/ingest/pathogen-annotations` sets organism, AMR genes, serotype and virulence factors of a DRS object, for example after AMRFinderPlus or serotyping. Before, every HTTP route wrote these fields empty, so the Beacon filters `amrGene` and `serotype` could not match data added through the API. A second call updates the annotation in place. Same auth as the other ingest routes. Docs: `docs/INGEST-LAB-KIT.md`, `docs/AFRICA-DEPLOYMENT.md`.
- **Fix: `POST /api/v1/ingest/ont-metrics` checked no role.** The docs said it needs the same auth as the other ingest routes; it now does (`ferrum:collector` or admin when ingest authentication is on). `ferrum pipeline qc` takes `--bearer` (or `FERRUM_BEARER`) for this. The docs named the body field `object_id`; the route reads `drs_object_id`, and the docs now say so.

## [0.3.26] - 2026-12-14

Tag `v0.3.26`. Pins ga4gh-infra `ga4gh-infra-v0.2.16` (broker `prompt` and `/logout`) and Solum v0.1.3. Helm, `deploy/.env.example` and the demo compose keep the published v0.3.25 images until the image workflow publishes this tag.

- **UI single sign-on.** Signed out with a broker configured, the UI tries one silent sign-in per tab (`prompt=none`, ga4gh-infra 0.2.16 broker). A Keycloak session from another app on the same broker signs Ferrum in; without one the broker answers `login_required` and the UI stays signed out without an error screen. After sign-in the UI returns to the page you were on. Signing out also ends the identity-provider session through the broker `/logout`. Needs the ga4gh-infra 0.2.16 broker (`prompt` and `/logout`).
- Helm (`values.yaml` tag, chart `version`/`appVersion`), `deploy/.env.example` and the demo compose use the published v0.3.25 images: gateway `v0.3.25-full-infra@sha256:8b9a3d8d…` and UI `v0.3.25@sha256:b149df10…`, multi-arch indexes from image workflow 49158318423 (suite 2026.12).

## [0.3.25] - 2026-12-13

Tag `v0.3.25`, cut for suite 2026.12. It carries the crypt4gh-rs move below, pins ga4gh-infra `ga4gh-infra-v0.2.15` (0.2.14 published no images) and HelixTest `v0.1.8`. `VERSIONS.lock` still names Solum v0.1.2: Solum v0.1.3 is built on this tag. Helm, `deploy/.env.example` and the demo compose keep the published v0.3.23 images until the image workflow publishes this tag. `v0.3.24` is not retagged.

- **crypt4gh from the shared repository.** `third_party/crypt4gh` moved to [SynapticFour/crypt4gh-rs](https://github.com/SynapticFour/crypt4gh-rs), pinned by revision in `[patch.crates-io]` and allowed in `deny.toml`, so HelixTest, Solum and Synaptic Core can use the same tree. The move brings fixes found while making its test suite run: passphrase-protected OpenSSH keys load (big-endian AES-CTR) and a wrong passphrase is an error instead of a panic; `crypt4gh::decrypt` returns the right bytes for a range (Ferrum reads ranges through `SegmentLayout`, so DRS and htsget were not affected); the sender's private key and the plaintext header packet are no longer written to debug logs; the command-line dependencies (`clap`, `rpassword`, `pretty_env_logger`, `regex`) are no longer compiled. The Python interop and segment-nonce tests for the format now live there; `crates/ferrum-crypt4gh/tests` keeps the service-level tests.

## [0.3.24] - 2026-12-10

Tag `v0.3.24`. UI access workflows, the Vitest advisory bump, and the ga4gh-infra pin `ga4gh-infra-v0.2.14`. `v0.3.23` is not retagged. Showcase image digests are recorded after the image workflow publishes this tag.

- **Security: UI test runner.** `services/ui` Vitest is 4.1.12 (`@vitest/mocker` 4.1.12). That closes the development-scope Dependabot alerts for path traversal and mock registration in Vitest 3.2.x, and drops `tinypool` 1.1.1 (prototype-pollution gadgets). `overrides.tinypool` stays at `>=2.1.2` so a later tool cannot pull the old line back in. Dev-only; the gateway image does not ship these packages.
- Demo compose and `docs/COMPOSE-IMAGE-PINS.md` pin the published `v0.3.23-full-infra` and `ferrum-ui:v0.3.23` indexes from image workflow 48350715136.
- **UI: my requests and access.** Access shows request, status, decided by, and expiry from `GET /access/v1/me/access-requests`, `GET /access/v1/access-requests/:id`, and `GET /access/v1/me/grants`. When ADS is not configured the list is an empty state. Approval updates that list; the passport card no longer tells the researcher to sign in again. Ferrum already checks the grant on each read.
- **UI: allow-listed analyses.** `GET /admin/config` publishes `compute.tes_allowed_images` from `FERRUM_TES_ALLOWED_IMAGES` (not a Passport visa). Workflows offers only the tools on that list and submits them with `POST /ga4gh/tes/v1/tasks` using the configured image and a fixed command. GATK and Tiny Germline stay hidden unless their images are listed. An empty list leaves the existing curated workflows unchanged.
- **UI: BioResearch Assistant link.** `FERRUM_UI_ASSISTANT_URL` is published as `assistant_url` on `GET /admin/config`. The sidebar link is shown only when that URL (or `VITE_ASSISTANT_URL`) is non-empty.

## [0.3.23] - 2026-12-09

Tag `v0.3.23`. Crypt4GH at rest is the default, htsget serves plaintext tickets for encrypted objects, sync re-wraps a header for the hub, and Ferrum crates use `time` instead of chrono. `v0.3.22` is not retagged. This commit still pins the local demo compose to the published v0.3.22 indexes; the v0.3.23 indexes are recorded after the image workflow publishes them.

- **Upload form sends `encrypt=false` when the box is unchecked.** The server now encrypts an upload that omits the field. The form used to omit the field, so clearing the box still stored Crypt4GH. A checked box sends `encrypt=true`; a cleared box sends `encrypt=false`.
- **Residency log range on SQLite included bound rows inconsistently.** Rows are stored as `…T08:00:00.123456Z`, but `from`/`to` were bound as `…+00:00` text, which sorts below the stored text of the same instant; an entry exactly at `to` (or within the same second, depending on digits) was left out. Bounds are now bound in the stored shape, rounded inwards to whole microseconds. Postgres was not affected.
- **chrono replaced by time (#142, ADR-040).** All Ferrum crates use `time::OffsetDateTime`; sqlx uses its `time` feature. Wire formats are unchanged and pinned by `timefmt` golden tests and the residency hash pin; serialized timestamp fields use `timefmt::serde_utc`. `timefmt::parse_rfc3339` now returns `OffsetDateTime` (the `_time` variant and the chrono bridges are removed). chrono remains only as a transitive dependency of `htsget-config`; the `deny.toml` exception is narrowed to that.
- **Sync to the hub keeps Crypt4GH end to end (ADR-041, decision A).** Before, an encrypted edge object reached the hub as an ordinary upload and was encrypted a second time, unreadable there. `sync push` and `sync export` now re-wrap the header for the hub's public key (body unchanged); the hub upload accepts `already_encrypted=true` + `crypt4gh_key_id`, opens the file with its key, checks every segment and the plaintext `expected_sha256`, and stores it as sent with the plaintext size. The hub key comes from `[sync] hub_public_key` or `GET /api/v1/ingest/crypt4gh-public-key` (new, unauthenticated; returns key id, base64 key, SHA-256 fingerprint, which `sync push` prints). Export manifests are version 2 with per-file `encrypted`, `crypt4gh_key_id`, `size`, `sha256`. `ci-field-sync-e2e.sh` now checks the hub's bytes, `/stream` and the bundle, not just the queue state.
- **htsget works with standard clients on encrypted objects (ADR-041, decision A).** A region or header request without `X-Crypt4GH-Public-Key` on a Crypt4GH object (data, index or both) gets a plaintext ticket: the region is computed on the plaintext and served by `/stream`. With the header the ticket stays Crypt4GH for that key. `encryption.crypt4gh_decrypt_stream = false` restores the old 400.
- **`Range` on `/stream` for Crypt4GH objects** returns plaintext bytes (was 400), reading and decrypting only the 64 KiB segments the range touches; resume tokens use the same path. New `ferrum_crypt4gh::SegmentLayout` (header parse, plaintext size, segment mapping, per-segment tag check) and `ferrum_drs::plaintext_storage::PlaintextStorage` (read-only plaintext view of an `ObjectStorage`; a failed tag check is an I/O error, never a short read).
- **Crypt4GH at rest is the default (ADR-041).** Multipart uploads are encrypted to the node key unless the client sends `encrypt=false` or `[ingest].default_encrypt_upload = false` (logged at start). The key directory defaults to `<local objects root>/.crypt4gh-keys`; S3 storage needs `FERRUM_ENCRYPTION__CRYPT4GH_KEY_DIR` or, in Helm, `config.encryption.keySecret` (the chart refuses to render without one). On first start the gateway creates the key (0600, atomic, verified) and asks to back it up; it does not start when the key is missing but objects are encrypted to it, when half a pair exists, or when no key directory is known (`[encryption].generate_node_key` turns creation off). `ferrum-node-keygen` uses the same code and `CRYPT4GH_KEY_OWNER` (ferrum-init: 65532, the distroless `nonroot` user); before, it left the secret key world-readable.
- **DRS `size` of an encrypted upload is the plaintext size.** It was the size of the stored Crypt4GH blob, while `/stream` returned the plaintext and the checksums described the plaintext; size-checking clients saw a mismatch.
- **Encrypted objects work in the paths that read stored bytes.** Beacon VCF indexing (post-ingest hook, `publish`, `ferrum pipeline index-beacon`) and the integrity check (`ferrum backup verify`, `[ops].verify_checksums_on_startup`) read the stored file directly and saw Crypt4GH bytes. They now decrypt with the object's node key through an OS pipe (`DecryptingReader`; no plaintext on disk; a failed tag check is an error at end of data, never a silently short file). `ferrum_core::crypt4gh_key_dir` resolves the key directory the way the gateway does.
- `edge-e2e-http.sh` (Android, iOS, Termux) uploads the same file as plaintext and with the default and prints both timings; first numbers in docs/PERFORMANCE-CRYPT4GH.md.
- **Security: Crypt4GH segments now each get their own nonce.** The vendored `crypt4gh` `encrypt` reused one random nonce for every 64 KiB segment under the same session key (upstream bug; found through CodeQL alert #12). ChaCha20-Poly1305 with a repeated nonce leaks the XOR of plaintext segments and allows forged segments to anyone holding the ciphertext. Objects Ferrum encrypted at ingest before this change should be re-encrypted; see docs/CRYPT4GH.md, "Objects encrypted before 2026-12-09". New test `segment_nonces.rs`; the Python `crypt4gh` 1.8.6 decrypts the new output.
- **Security: a wrong passphrase for a Crypt4GH private key is now an error.** The vendored crate passed passphrase-protected keys through `encrypt` instead of `decrypt`, so the Poly1305 tag was never checked and a wrong passphrase returned a wrong key. Ferrum's own key store writes keys without a passphrase; keys made with the Python tool and a passphrase were affected. Interop tests use a Python-written key.
- Session keys and the private-key nonce in the vendored crate are drawn with `rng.gen()` instead of filling a zeroed buffer (CodeQL `rust/hard-coded-cryptographic-value` alerts #10, #11, #13: same randomness, no zero-initialised key material in the data flow).
- **`timefmt` supports `time::OffsetDateTime` (#142 step 2, ADR-040).** Same four wire formats and serde text as chrono, checked against the golden strings and on 20 000 instants; `serde_utc` / `serde_utc_opt` field modules, `parse_rfc3339_time`, and temporary `chrono_to_time` / `time_to_chrono`. `time` becomes a workspace dependency. No call site changes yet; no output changes.
- **Timestamp formats are pinned before chrono is replaced (#142, ADR-040, docs/TIME-MIGRATION.md).** New `ferrum_core::timefmt` (`WireTime::wire_rfc3339`, `wire_millis_z`, `wire_micros_z`, `parse_rfc3339`); every formatting and parsing call site uses it. Golden tests pin all four wire formats and serde output, and a test pins the residency audit hash. No output changes.
- **UI: external DRS URLs are recognised by host, not by substring** (CodeQL `js/incomplete-url-substring-sanitization`). `drsStorage.ts` parses the access URL and compares its host, so `https://evil.example/raw.githubusercontent.com/…` no longer counts as an external 1000 Genomes/GitHub/FTP pointer. The check only labels objects in the UI; it never granted access.
- **Android edge build (experimental, ADR-039).** CI builds the edge gateway for `aarch64-linux-android` and `x86_64-linux-android` and runs the DRS ingest-stream smoke on Android 10 and 14 emulator images. This is not a run on a physical phone and not a field target; the Pi 5 stays the supported board (ADR-026). [FIELD-MOBILE.md](docs/FIELD-MOBILE.md).
- **iOS edge build (experimental, ADR-039).** CI builds the edge gateway and the new `ferrum-mobile` library for iOS devices and the simulator, packages `FerrumMobile.xcframework`, and runs the smoke plus an in-process start/stop/restart test in the iOS Simulator. Not a device run.
- **`ferrum-mobile` crate.** C ABI (`ferrum_mobile_start`, `_stop`, `_is_running`) to run the gateway inside an app. Gateway start-up moved from the binary to `ferrum_gateway::server`; `ferrum_gateway::request_shutdown()` stops it without a signal.
- **S3 is a feature of `ferrum-storage`.** `full` and `edge` builds keep it, so published binaries are unchanged. `--no-default-features` gateway builds and `ferrum-mobile` are local-files only and leave the AWS SDK out.
- **`[power] status_file`.** Battery state can come from a JSON file kept current by another process (`termux-battery-status` output or `{"source","percent","temperature_celsius"}`). Android blocks `/sys/class/power_supply` for apps. A file older than `status_max_age_secs` (default 300) counts as unknown battery.
- **`[power] thermal_low_power_celsius`.** Optional: LowPower at or above this battery temperature, also on AC. It never softens Emergency. The gateway logs the resolved power mode at start and on each change.
- **The gateway no longer ends the process itself in an embedding app.** A start-up failure (encryption on upload without Crypt4GH keys) returns an error instead of `process::exit(1)`; the binary still exits with status 1. Emergency power mode drains the gateway through `request_shutdown()`; the standalone binary then exits as before, an app using `ferrum-mobile` (`set_embedded(true)`) keeps running.
- **`FERRUM_WORKER_THREADS`** caps the gateway's Tokio worker threads (default: one per core).
- **Mobile CI is manual**, like the rest of product CI: `android-edge.yml` and `ios-edge.yml` run on `workflow_dispatch` ([docs/CI.md](docs/CI.md)).
- **FIELD-MOBILE.md** describes the field workflow the phone serves (targeted pathogen sequencing; the phone takes sample capture, results and sharing, not MinKNOW or basecalling), two demo scenarios, and the Android and iOS background limits.
- **Release musl binaries build with `--locked`** (`cross build` in `release.yml`), like the macOS builds and every Dockerfile. `scripts/build-edge-native.sh` does the same. A release can no longer resolve dependency versions that differ from the checked `Cargo.lock`.
- **`ferrum-discovery` tests start without a cached registry listing.** wiremock reuses pooled servers, so a URL could repeat across tests while the listing cache is process-wide; `resolve_artifact_reuses_cached_listing` then failed depending on test order.
- **OpenSSH ed25519 keys work with Crypt4GH.** The vendored `crypt4gh` copied the ed25519 bytes instead of converting them to X25519, so a file encrypted to an OpenSSH public key could not be opened by anyone, and files the Python tool encrypted to an OpenSSH key did not open in Ferrum. The conversion now follows libsodium (Edwards to Montgomery for the public key, SHA-512 and clamping for the secret). New interop tests decrypt a Python file encrypted to an OpenSSH key and round-trip Ferrum's own encryption; both failed before.
- **RUSTSEC-2026-0620 cleared.** `curve25519-dalek` 4.1.3 is gone from the lockfile. The vendored `third_party/crypt4gh` uses 5.1 directly, and its key exchange no longer comes from `crypto_kx` 0.2.1 (which pins 4.x) but from `crypt4gh::kx`, which computes the same bytes (known-answer tests from `crypto_kx` 0.2.1; the Python-encrypted interop fixture still decrypts). The advisory affected 4.x only on nightly builds on AVX-512 CPUs; Ferrum builds on stable.
- Demo compose and `docs/COMPOSE-IMAGE-PINS.md` pin the published `v0.3.22-full-infra` and `ferrum-ui:v0.3.22` indexes from image workflow 48105884909.

## [0.3.22] - 2026-12-08

Tag `v0.3.22`. The crate version reported by `/health` and service-info matches this image tag. `v0.3.21` is not retagged; that image already contains the schema fix and still prints `0.3.20`.

## [0.3.21] - 2026-12-08

Tag `v0.3.21`. Images for linux/amd64 and linux/arm64. The demo compose digest stays on the published `v0.3.20` index until this tag's images exist.

- **Each service OpenAPI document defines the schemas it cites.** DRS registers service info, organization, checksum input, and provenance nodes and edges. WES registers provenance and the reference warning. A cited name such as `ferrum_core.Checksum` is copied from the registered `Checksum` schema, so Swagger UI no longer reports a missing resolver. The merged dump and a per-service test both fail if a local schema reference has no definition.

## [0.3.20] - 2026-12-08

Tag `v0.3.20`. Pins ga4gh-infra `ga4gh-infra-v0.2.13`, the tag the demo broker already runs. Images for linux/amd64 and linux/arm64. The demo compose digest stays on the published `v0.3.19` index until this tag's images exist.

- **Swagger UI has an Authorize button.** DRS, Beacon, htsget, WES, TES and TRS declare the GA4GH Passport as an optional HTTP bearer scheme (`bearerAuth`) in `openapi.json`. Anonymous reads stay possible where the handler allows them; the second, empty security requirement says so.

## [0.3.19] - 2026-12-06

Tag `v0.3.19`. Images for linux/amd64 and linux/arm64. Demo compose, Helm, and `.env.example` pin the published `v0.3.19-full-infra` and `ferrum-ui:v0.3.19` indexes.

- **Crypt4GH server keys are per object.** `storage_references.crypt4gh_key_id` names the one server key that opens that file. The key directory holds every `{id}.sec` / `{id}.pub` the archive needs. Stream, checksum, htsget and header rewrap load that id. A row with no id still uses `crypt4gh_master_key_id`.
- **Workspace invite SMTP compiles** with `--features email`. The demo image does not enable that feature. Public contact stays a mailto link.

## [0.3.18] - 2026-12-06

Tag `v0.3.18`. Pins ga4gh-infra `ga4gh-infra-v0.2.12`, the tag the demo broker image already runs. That tag keeps the authorization code out of the broker log. The gateway and UI dependency lines move forward on the same major. Images for linux/amd64 and linux/arm64.

## [0.3.17] - 2026-12-05

Tag `v0.3.17`. Same ga4gh-infra pin as v0.3.16 (`ga4gh-infra-v0.2.11`). Images for linux/amd64 and linux/arm64. `v0.3.16` is the previous image: it hashes stored Crypt4GH bytes and has no download rewrap.

- **DRS checksums of a Crypt4GH object are the plaintext** that `/stream` returns after the node key decrypts it. A missing node key fails the checksum and does not publish the ciphertext hash. The catalog `size` stays the stored byte count.
- **Download rewrap.** `GET .../stream` with `X-Crypt4GH-Public-Key` re-wraps the header for that key and copies the body. The same URL without the header still returns plaintext for analysis, WES, TES, whole-object htsget and the UI. A rewrap request on `GET .../access/{id}` returns a Ferrum `/stream` URL instead of a presigned bucket URL. `tools/crypt4gh-download.sh` performs that call. Decryption stays with an existing Crypt4GH v1 tool. The gateway `Crypt4GHLayer` stays unmounted: `/stream` already chooses plaintext or rewrap.
- **Downloader design.** [CRYPT4GH-DOWNLOADER.md](docs/CRYPT4GH-DOWNLOADER.md) records whether a pure-Rust client is worth building and how it would speak DRS, htsget and Crypt4GH v1. It is not a released binary.

## [0.3.16] - 2026-11-28

Tag `v0.3.16`. Revoked Visas stop working within 60 s. Same ga4gh-infra pin as v0.3.15 (`ga4gh-infra-v0.2.11`). Images for linux/amd64 and linux/arm64.

- **External auth: revoked Visas stop working within 60 s (ADR-038).** Visas fetched from UserInfo used to be cached until the token's `exp`, so a Visa revoked at the visa-registry or a Passport revoked at the broker kept working for the rest of the token's lifetime. They are now reused for at most `FERRUM_AUTH__USERINFO_CACHE_SECS` seconds (default 60, `0` = no cache, max 3600), never past `exp`.

## [0.3.15] - 2026-11-28

Tag `v0.3.15`. External auth fails closed after a broker restart. Pins ga4gh-infra `ga4gh-infra-v0.2.11` (`VERSIONS.lock`, `ga4gh-clearinghouse` git dependency, compose build arg). Images for linux/amd64 and linux/arm64 as in v0.3.14.

- **External auth: UserInfo 401/403 rejects the token (ADR-037).** For a Passport with an empty `ga4gh_passport_v1`, a 401 or 403 from the issuer's UserInfo used to fall back to identity-only access (ADR-036). After a broker restart that kept serving data the identity alone allows. Now 401 and 403 reject the token; an unreachable issuer, a timeout or another status still gives identity-only access. Needs ga4gh-infra v0.2.11 or later when the broker runs with `embed_visas = true` (older brokers answer 401 for users without Visas).

## [0.3.14] - 2026-11-27

Tag `v0.3.14`. Federated Beacon reaches peers configured as in docs/FEDERATION.md; a two-node Edge walkthrough without Docker. Images for linux/amd64 and linux/arm64 as in v0.3.13.

- **Federated Beacon: peer URL.** A peer `beacon_endpoint` written without a trailing slash, as in `docs/FEDERATION.md` (`…/ga4gh/beacon/v2`), lost its last segment when the query path was joined. The request went to `…/ga4gh/beacon/g_variants/query`, a Ferrum peer answered 404, and only the local result came back with a warning. The endpoint now gets a trailing slash when the config is read. The rate-limit test had the wrong path built in; it now uses `/ga4gh/beacon/v2/g_variants/query`. A new test puts the variant only on a peer mounted under `/ga4gh/beacon/v2`.
- **Federated Beacon: count with union.** With `requestedGranularity=count` and `aggregate_strategy = "union"`, a positive peer count came back with `exists: false`. A positive count from the local node or any peer now sets `exists: true`.
- **Demo images.** `demo/docker-compose.demo.yml` pins `ferrum:v0.3.13-full-infra` and `ferrum-ui:v0.3.13` by their multi-arch index digests (amd64 and arm64); it pinned v0.3.12 until now.

## [0.3.13] - 2026-11-21

Tag `v0.3.13`. Passports without Visas are accepted again (ADR-036); dependency updates. Images for linux/amd64 and linux/arm64 as in v0.3.12.

- **Passport without Visas (ADR-036, amends ADR-034).** External auth: a validated Passport whose `ga4gh_passport_v1` is present and empty no longer gets 401 when UserInfo fails. Ferrum still asks UserInfo (older brokers send `[]` when Visas live there); without an answer the request continues with the identity only and no Visa-based access. The empty result is cached for 300 s (bounded by `exp`). A Passport without the claim keeps ADR-034 (fail closed). This fixes the ferrum+infra HelixTest check "Passport accepted on Ferrum DRS" (broken since v0.3.7).
- **htsget on GIAB data (evidence).** `docs/evidence/2026-11-21-htsget-giab/` records the v0.3.12 release binary on GIAB HG002 slices (Illumina BAM, ultralong ONT BAM, NIST v4.2.1 benchmark VCF.gz and BCF): 36 of 36 region/header cases pass. `scripts/giab-htsget-check.sh` repeats the run.
- **Dependencies (Dependabot #145-#148).** `ferrum-init` runtime on Alpine 3.24 (was 3.19); UI build stage on Node 26 (was 22); UI minor/patch updates (Radix, TanStack, react-hook-form, zustand, cytoscape, Playwright, ...); `actions/upload-artifact` v7 and `actions/download-artifact` v8 in the GHCR workflow; aws-smithy / aws-credential-types patch updates.
- **Demo images.** `demo/docker-compose.demo.yml` pins `ferrum:v0.3.12-full-infra` and `ferrum-ui:v0.3.12` by their multi-arch index digests (amd64 and arm64); the `platform: linux/amd64` lines are gone. Until now the demo pinned v0.3.10 images.

## [0.3.12] - 2026-11-20

Tag `v0.3.12`. Fixes the arm64 gateway image build; the first tag with GHCR gateway images for linux/amd64 and linux/arm64. Code is otherwise the same as v0.3.11.

### Fixed

- **arm64 gateway images.** `deploy/Dockerfile` declared `ARG TARGETARCH=amd64`. The default replaced the platform BuildKit sets, so the arm64 build compiled for `x86_64-unknown-linux-musl` and failed (`aws-lc-sys`: `-march=x86-64` on arm64). The gateway publish step needs both architectures and was skipped, so **tag v0.3.11 has no `ferrum` gateway images on GHCR** (`ferrum-ui:v0.3.11` exists). Use v0.3.12.
- **GHCR publish step.** It collected digests with the pattern `gateway-digest-<variant>-*`, which for `full` and `edge` also matched the `-infra` variants; the "two digests" check failed. It now downloads the amd64 and arm64 digest by exact name.

## [0.3.11] - 2026-11-20

Tag `v0.3.11`. No `ferrum` gateway images were published for this tag (arm64 build failed, see 0.3.12); binaries, Helm chart and `ferrum-ui` images exist. First release under Apache-2.0. htsget serves region and header tickets (htsget-rs); Rust 1.100; GHCR images for linux/amd64 and linux/arm64. CI pins HelixTest `v0.1.4`, which expects those tickets (`v0.1.3` expected region requests to be refused with 400). `demo/docker-compose.demo.yml` keeps the v0.3.10 image digests until the v0.3.11 digests are recorded after publish.

- Licence is Apache-2.0 (from #136). Versions released before this change were published under the Business Source License 1.1. See [LICENSING-HISTORY.md](LICENSING-HISTORY.md).
- Dependabot is enabled again: weekly grouped updates for Cargo, GitHub Actions and the UI, monthly for Docker base images. Semver-major bumps stay manual.
- GHCR images (`ferrum` in all four variants, `ferrum-ui`) are published for linux/amd64 and linux/arm64 from this tag on. The gateway builds natively on an arm64 runner; tags published earlier stay amd64-only.
- ga4gh-infra `ga4gh-infra-v0.2.9` (was v0.2.6): clearinghouse on jsonwebtoken 12 / rsa 0.10. `extract_visas` now takes the raw Passport JWT (ADR-006, UserInfo Visas). Compose image defaults `:0.2.9`.
- Toolchain Rust 1.100.0 (was 1.91.1); every crate declares `rust-version = "1.100"`. sqlx 0.9 with libsqlite3-sys 0.40 (bundled SQLite 3.54, fixes RUSTSEC-2026-0459). Dynamic SQL built from dialect-specific constants is marked with `sqlx::AssertSqlSafe`; no SQL text comes from requests.
- Security updates: `jsonwebtoken` 12 and `rsa` 0.10 (fixes RUSTSEC-2023-0071, Marvin, and the `crypto-bigint` timing issues), lettre 0.11.24, quinn, rustls-webpki, webpki-roots, zstd and zip 9.0.5 via lockfile updates, opendal 0.59 (optional backend), UI npm fixes; unused `zod` removed.

### Compose

- **`ferrum-init` builder image.** Compose passed `RUST_BUILDER_IMAGE` to both the gateway (Debian builder) and `ferrum-init` (Alpine builder). With a Debian image set, as in the HelixTest workflows, the init build failed (`apk`: exit 127). `ferrum-init` now reads `RUST_INIT_BUILDER_IMAGE`; the default is unchanged.

### S3-compatible stores

- **S3 uploads to SeaweedFS/MinIO stored the aws-chunked framing.** aws-sdk-s3 adds CRC checksums to uploads and sends streaming bodies as `aws-chunked` with a trailer; SeaweedFS 3.80 (the demo object store) kept the chunk framing as object bytes, so Crypt4GH-encrypted ingests could not be decrypted (DRS `/stream` returned an empty body; CI "Docker TES + pilot smoke": "Crypt4GH stream byte mismatch"). With a custom `s3_endpoint` the client now sends and checks checksums only where an operation requires them. AWS S3 itself (no custom endpoint) is unchanged.

### htsget regions

- **htsget region tickets.** `referenceName` / `start` / `end`, POST `regions` and `class=header` now return tickets computed by htsget-rs (`htsget-search` 0.14, `htsget-storage` 0.7, MIT) from the object's index (BAI, CRAI, TBI, CSI). Index objects are found through metadata `htsget.index` or the name `<data name>.bai|.crai|.tbi|.csi` in the same dataset. Without an index a region request returns 404 `NotFound`; before, every region request returned 400.
- **Record-exact BGZF tickets.** For plain BAM, VCF.gz and BCF the ticket is built from the index with noodles: the header ends at the first record, and the first and last block of each index chunk are cut at the record boundary and served as `data:` URLs. Block-aligned ranges are not a valid file when records span blocks (htslib writes every BCF that way) or when the header shares a block with records.
- **Crypt4GH region tickets.** For encrypted objects the requester sends an X25519 public key (`X-Crypt4GH-Public-Key`); the ticket is a Crypt4GH header re-encrypted for that key with an edit list, plus ciphertext ranges from `/stream?raw=true`. One region per request; Crypt4GH BCF regions return 400.
- **DRS `/stream` ranges.** Plain objects: `Range` reads only the requested bytes (`ObjectStorage::get_range`). `?raw=true` serves the stored Crypt4GH ciphertext with `Range`.
- **crypt4gh.** `third_party/crypt4gh` is EGA-archive/crypt4gh-rust main (the API htsget-rs needs) instead of the earlier fork; upstream debug lines that logged key material are removed (see `third_party/crypt4gh/README-SynapticFour.md`).

## [0.3.10] - 2026-10-19

Tag `v0.3.10`. Nested GA4GH Swagger UI must fetch the nested OpenAPI path (not host-root `/openapi.json`).

### Fixed

- **Swagger UI OpenAPI URL under nest.** Each product mounts `SwaggerUi` under `/ga4gh/…` (or `/cohorts/v1`, `/passports/v1`). The UI config still pointed at `/openapi.json` on the host root (404) while the JSON is served at `/ga4gh/…/openapi.json`. Set `Config::new([nested path])` so the initializer fetches the nested URL. Affects DRS, Beacon, WES, TES, htsget, TRS, Crypt4GH, cohorts, passports.

## [0.3.9] - 2026-10-17

Tag `v0.3.9`. Contabo evaluator UX: workspaces sign-in copy (no raw non-JSON), honesty banner for docker+allowlist TES, DE/EN copy that GATK is not allowlisted.

### Fixed

- **Workspace list errors.** Unsigned-in / routing failures show sign-in guidance instead of “Unexpected non-JSON response…”.
- **Honesty banner.** Shown for `tes_backend=docker` with Passport (public allowlist demos), not only `noop`.

## [0.3.8] - 2026-10-17

Tag `v0.3.8`. Fix Contabo crash: TES docker must honor `DOCKER_HOST` (socket proxy). Do not move `v0.3.7`.

### Fixed

- **TES docker + `DOCKER_HOST`.** `DockerExecutor::connect_default` uses bollard `connect_with_defaults()` so `DOCKER_HOST=tcp://docker-proxy:2375` works. `connect_with_local_defaults()` ignored TCP and panicked looking for `/var/run/docker.sock` (Contabo `v0.3.7-full-infra` crash loop).

## [0.3.7] - 2026-10-17

Tag `v0.3.7` (TES docker + Metadata groups + SeaweedFS release hygiene). Do not move `v0.3.5`. Remote tag `v0.3.6` already existed as a docs-only prep cut — this release is **v0.3.7**. Showcase Contabo pin moves to `v0.3.8-full-infra` after the DOCKER_HOST fix.

### Security

- **Broker `groups` for field roles.** External Passport tokens may carry a broker-flattened `groups` claim (AffiliationAndRole values the broker already verified). `can_analyze` / `can_ingest` / `can_sync` / `is_admin` honor those groups when Visa objects are empty — e.g. Visa Registry–issued JWTs whose `iss` is not the Passport broker.
- **Optional Visa Registry TrustedBroker.** `FERRUM_AUTH__VISA_ISSUER` + `FERRUM_AUTH__VISA_JWKS_URL` (or `[auth].visa_issuer` / `visa_jwks_url`) add a second clearinghouse trusted issuer so UserInfo Visa JWTs from a separate Visa Registry verify.
- **TES image allowlist.** When `FERRUM_TES_ALLOWED_IMAGES` is set (comma-separated refs, prefer `@sha256:` digests), Docker TES refuses any other image (403). Unset remains unrestricted for private pilots.
- **WES→TES Bearer forward.** WES submits the caller's Passport Bearer to TES create/cancel/poll so loopback TES with `require_auth=true` works.

### Added

- **`full-infra` includes `tes-docker`.** Published `full-infra` images compile Bollard so `FERRUM_TES_BACKEND=docker` fails closed only when the daemon/`DOCKER_HOST` is unreachable, not because the feature is missing.

### Behavior changes

- **Edge listen address.** A gateway built without the `full` feature listens on `127.0.0.1:8080` when neither a configuration file nor `FERRUM_BIND` sets `bind`. The full profile stays `0.0.0.0:8080`. A file `bind` or `FERRUM_BIND` still wins. Inside a container, set `FERRUM_BIND` (for example `0.0.0.0:8080`) and control exposure with the published port or a firewall. Ferrum-Lab-Kit sets that variable explicitly. The Demo Pi installer and village compose need the same explicit bind (see `_review/edge-bind-usage.md`).
- **Fail closed on a bad config.** A `config.toml` found on the default search path that does not parse stops the process. The gateway does not discard that error and fall back to the default bind.
- **Registration.** `create_object_with_id` inserts the object row and its storage reference in one transaction. Local ingest writes a `.ferrum-partial-*` file, commits, then renames, so process death does not leave a final file without a row.
- **Residency appends.** Concurrent appends read the previous hash and insert the new row in one transaction. `POST /register` records `data_uploaded` and fails the request when that insert fails. ONT ingest still uses `append_warn` and is not fail-closed.
- **Checkpoint and backup publish.** The emergency note and field backup archives are written to a temporary file, fsynced, and renamed onto the final name. Startup does not read the note.
- **Stale partials.** At startup, `.ferrum-partial-*` files older than one hour are removed from the object directory, the directory that contains the emergency note, and the `backups` directory under the Ferrum data directory. Other files are left in place. A newer partial is left in place.

### Reference object store + release hygiene

- **SeaweedFS 3.80** replaces MinIO in reference Compose, offline bundle, and Helm `values-local` (Apache-2.0; auto-create bucket). Digests in [docs/COMPOSE-IMAGE-PINS.md](docs/COMPOSE-IMAGE-PINS.md). **Garage** is AGPL-3.0 (upstream repo) — tested alternative; **MinIO** is BYO only (Hub/binary unavailable). [docs/TESTED-S3-BACKENDS.md](docs/TESTED-S3-BACKENDS.md).
- **Release workflow** — offline image bundle is optional/`continue-on-error`; GitHub Release still publishes binaries, Helm, SBOM when the bundle pull fails.
- **Makefile / scripts** — detect `docker compose` or standalone `docker-compose` (`deploy/scripts/compose-cmd.sh`).
- **Compose digests** for postgres, SeaweedFS, Keycloak, nginx, demo GHCR images; ga4gh-infra local build remains an exception.
- **Docs** — [DEPLOYMENT-SHAPES.md](docs/DEPLOYMENT-SHAPES.md): edge = one process + SQLite/local files; full = gateway + Postgres + object storage (+ optional IdP). Offline edge marked **documented-not-verified**. “All APIs in one offline binary” is not verified as a single claim.
- **Clippy 1.99** — allow `result_large_err` where handlers return axum `Response` as `Err` (gateway / htsget / reference).

## [0.3.5] - 2026-10-12

Tag `v0.3.5` on origin (`ae3762b0`). GitHub Release workflow may have failed on the MinIO offline pull — create the Release by hand if assets exist (see RELEASING.md / U2 notes). `GA4GH_INFRA_REF` → `ga4gh-infra-v0.2.6`.

### Security

- **UserInfo Visas for empty `ga4gh_passport_v1`** — external auth only. After validating the access token, if Visas are empty, Ferrum GETs `userinfo_endpoint` from OIDC discovery of the **configured issuer** (not from token claims), forwards the Bearer, caches by SHA-256(token) until token `exp` (max 1024 entries). Fail closed on errors/timeouts/401 (broker restart). Default broker embed behaviour unchanged. ADR-034.
- **`authorization_denied` gap closed** — `missing_bearer` from DRS mutations/ingest, `require_passport_for_bytes`, and `GET /api/v1/audit/residency`; `forbidden` from DRS `access.rs`. Same rate limit and IP minimization. ADR-032 consequences updated.

### Fixed

- **`Dockerfile.init` MinIO client** — `dl.min.io` returns HTTP 410. Pin GitHub release `RELEASE.2025-08-13T08-35-41Z`, verify SHA-256, retry thrice, fall back to `third_party/mc/`, or skip with a clear error (`deploy/scripts/fetch-mc.sh`).

## [0.3.4] - 2026-10-12

Crate versions and pins match tag `v0.3.4`. `GA4GH_INFRA_REF` remains `ga4gh-infra-v0.2.4`.

### Security

- **Optional Passport for DRS bytes** — `auth.require_passport_for_bytes` (env `FERRUM_AUTH__REQUIRE_PASSPORT_FOR_BYTES`, default **false**). When true, `/stream` and `/access/*` return 401 without a bearer even for objects with no dataset or workspace. Catalog and metadata reads stay anonymous for unbound objects. Why anonymous reads succeed with `require_auth=true` otherwise: [GA4GH.md](docs/GA4GH.md). ADR-030.
- **`GET /api/v1/audit/residency` requires a bearer** when `require_auth` is on (401 JSON). `/residency/verify` stays unauthenticated. ADR-031.
- **`authorization_denied` residency events** — the auth middleware appends them for invalid, expired, revoked, or wrong-audience tokens. Rate limited (`audit.denied_events_per_minute`, default 30, 0 disables). Client address is minimized in `destination` (`audit.anonymous_client_ip` = `omit` default, `truncated`, `full`). No token or `Authorization` header is stored. The reason and optional audience are encoded in the `drs_id` column as `reason=<reason>[;aud=<audience>]` because the residency table has no dedicated columns. **Not yet wired:** `missing_bearer` and DRS-level `forbidden` events. ADR-032.

### Added

- **`full-infra` gateway variant** (default `full` features + `external-auth`) in `gateway-build-flags.sh`, `build-variant-image.sh`, `ghcr.yml`, and [IMAGE-VARIANTS.md](docs/IMAGE-VARIANTS.md). ADR-029.
- [docs/FERRUM-UI-AUTH.md](docs/FERRUM-UI-AUTH.md) — `GET /admin/config` auth fields, broker-fragment sign-in flow (the UI is not a confidential client), laptop stack notes.
- `deploy/docker-compose.full-infra-ui.yml` — overlay for a laptop `full-infra` stack. **Unproven:** `docker compose config` accepts it; no stack was started.

### Changed

- **HelixTest stubs are labelled simulated** — with `FERRUM_WES_HELIXTEST_STUBS` or `FERRUM_TES_HELIXTEST_STUB` set, WES/TES `service-info` description includes `SIMULATED / NON-PILOT` and tags carry `simulated=true` / `helixtest_stubs=true`. Stubs off: no marker. `TesServiceInfo` gains optional `description` and `tags` (omitted when empty). ADR-033.
- **Post-ingest pipeline** — default Beacon dataset is `default`; `POST` object creation schedules the post-ingest hooks.
- **VCF index coordinates** — `beacon_variants` stores 0-based half-open `[POS-1, POS)`; covered by a test.
- **Offline bundle** — `export_offline_bundle.sh` retries each `docker pull` (3 tries, 5 s apart). The bundle needs only the MinIO server image; the `mc` client is not required.

### Fixed

- Every `AppState` literal sets `require_passport_for_bytes`; the gateway reads it from config with the env override.

## [0.3.3] - 2026-10-03

Crate versions match tag `v0.3.3`. The git tag is not created in this commit. `GA4GH_INFRA_REF` is `ga4gh-infra-v0.2.4` (`999b103`), which is on origin.

### Security

- **DRS mutations require a bearer token** when `FERRUM_AUTH__REQUIRE_AUTH=true`, including `POST /ga4gh/drs/v1/objects` with no `workspace_id`, plus object `PUT`/`DELETE` and `POST /ingest/file`, `/ingest/url`, and `/ingest/batch`. Missing token is 401. ADR-027. `scripts/seed-edge-demo.sh` and `scripts/seed-pilot-demo.sh` send `Authorization: Bearer` from `FERRUM_PASSPORT_JWT` and exit if that variable is unset. `GET /api/v1/audit/residency/verify` stays unauthenticated and returns chain metadata only.
- **External JWKS discovery** — when `auth.mode` is `external` and neither `jwks_url` nor `jwks_file` is set, Ferrum reads `{issuer}/.well-known/openid-configuration`. The document issuer must match, and `jwks_uri` must use the same scheme. An explicit JWKS URL or file skips discovery. `require_auth` stays default true. ADR-028.
- **rustls 0.23.45** — RUSTSEC-2026-0285. `cargo deny` is part of `make verify-release`.

### Fixed

- **ga4gh-infra Docker default** — `ARG GA4GH_INFRA_REF` in `deploy/Dockerfile`, `deploy/Dockerfile.gateway`, and `deploy/Dockerfile.init` is `ga4gh-infra-v0.2.4`, matching `VERSIONS.lock`. The clearinghouse git dependency uses the same tag.
- **h2 0.4.16+** — cargo-deny RUSTSEC-2026-0258 (unbounded empty DATA frames). Transitive via hyper; lockfile bump only.
- **jsonwebtoken 10 `rust_crypto`** — `ferrum-passports` now pins the crypto backend (same as `ferrum-core`). RS256 encode/decode round-trip in `keys.rs`; HS256 Edge mint round-trip in `edge_accounts.rs`. Without the feature the crate compiles and panics at runtime.
- **Demo compose images** — `demo/docker-compose.demo.yml` uses `ghcr.io/synapticfour/ferrum:v0.3.3` and `ferrum-ui:v0.3.3` (not `:latest`). Same pin as Helm / `VERSIONS.lock`.

### Changed

- **Service registry heartbeat** — `discovery.heartbeat_interval_secs` defaults to 300. `0` registers once. Each tick re-POSTs the same body. A failed tick is logged and the process stays up. Graceful shutdown sends `DELETE` for the services this process has enabled. A service left on from an older config is not deleted. SIGKILL leaves the row. Set the registry `stale_after_seconds` to at least twice the heartbeat (600 when the heartbeat is 300).
- **Demo deploy notes** — image variant table (external auth is `edge-infra`, linux/amd64), `/health` vs `/ready`, no Prometheus route, residency verify fields, and that DRS `access_url` is built from `FERRUM_DRS_HOSTNAME`.
- **Field edge board** — one supported board: Raspberry Pi 5, 8 GB (16 GB accepted), 64-bit OS, USB SSD or NVMe for the data directory. Pi 4 and 4 GB are not field targets. ADR-026. ARM64 CI is still a compile, not a boot of that board.
- **HelixTest ingest docs** — `docs/HELIXTEST-INTEGRATION.md`: default `--mode ferrum` does not hit `/api/v1/ingest/*`; opt-in `--mode ferrum-africa` does (`POST /api/v1/ingest/ont`). Lab Kit register/upload/jobs remain Ferrum unit tests. Linked to [Helix INVENTORY.md](https://github.com/SynapticFour/Helix/blob/main/INVENTORY.md) §1 Africa.
- **Portfolio map** — Helix is the VERIFY CLI around HelixTest. helixtest-action default binaries are **v0.1.3**, same as the suite pin.
- Helm chart `version` / `appVersion` **0.3.3**; default image `ghcr.io/synapticfour/ferrum:v0.3.3` (not `:latest`). ServiceAccount, security context, `/health`+`/ready`, `FERRUM_SERVICES__ENABLE_*`, adapter-mapped WES/TES/storage env. `deploy/.env.example` `FERRUM_VERSION=v0.3.3`.
- **CI** — push to `main` and pull requests run secret scan and dependency review. Product CI is `workflow_dispatch`. A `v*` tag publishes the GitHub Release and the GHCR images (`full`, `edge`, `edge-infra`, and the UI image). `make verify-release` is the local gate before the tag.
- **HelixTest pin** — tag **v0.1.3** (`HELIXTEST_SHA=1832c04`). Infra broker service-info is Level 0 so `--fail-level 2` is reachable. `v0.1.2` remains the previous cut.

## [0.3.2] - 2026-08-17

Patch so Docker TES image builds and NON-PILOT DRS checksums pass on GitHub-hosted CI. Crate versions match tag `v0.3.2`. Suite consumers pin **v0.3.2**.

### Changed

- Demo lifecycle workflow name/jobs labelled **NON-PILOT** (auth off, TES noop, stubs). Green CI is not certification.

### Fixed

- **Docker TES image build** — `ferrum-htsget` uses `utoipa-swagger-ui` 6 (vendored zip) instead of 7 (GitHub download at compile). CI `tes-docker` no longer fails on a truncated swagger-ui zip.
- **NON-PILOT DRS checksum** — `init-demo.sh` writes `test-object-1` bytes to a file before hashing and aborts on empty/`e3b0c442…`. A failed curl no longer seeds the empty-file digest while HelixTest downloads the real README.
- **DRS JSON vs official OpenAPI** — omit unset optional fields (`version`, `contents`, `AccessMethod.region`, …) instead of `null`; `created_time` / `updated_time` are RFC3339 (`…Z`), not chrono `Display`. HelixTest v0.1.2 fail-level 2 was a schema miss, not a WES-QUEUED flake.
- **ferrum+infra fail-level** — five infra tests passed on `a89a01b3` including Passport-on-DRS; HelixTest still exited 1 because overall level is 0 without a Level 0 test. Pin `4a10e12`. Workflow still parses the JSON if HelixTest exits non-zero.
- **ferrum+infra aai-broker** — pass `REGISTRY_BOOTSTRAP_API_KEY` (same value as visa-registry). Tagged broker defaults visa sources to `required=true` and reads that env at startup; missing it exits before `/service-info`. PEM 644 was a different, earlier crash.
- **Africa ont cleanup** — `ingest watch` ignored SIGTERM; `wait` after `kill` hung the job after HelixTest already printed OK. SIGKILL after 2s.
- **ferrum+infra report** — HelixTest stderr is not mixed into the JSON artifact; Python finds the last `{` if stdout is still dirty. Dump-step runs after HelixTest (`if: failure()`), not only after `make up-pilot-local`.
- **Africa ont job** — rust-cache + `timeout-minutes: 45`. `ad024d54` hit that ceiling compiling two LTO release binaries in one step (GitHub `cancelled`, no MinION evidence). Split compile steps; gateway is `--release --features edge`; `ferrum-cli` is the debug ingest client. Skip compile only when CI passes an explicit binary path — a rust-cache default-features gateway must not be treated as ready.
- **ferrum+infra** — `make up-pilot-local` chmod 644 on ga4gh-infra PEMs after `prepare-secrets`. Tagged `ga4gh-infra-v0.2.3` leaves them mode 600; visa-registry (uid 1000) then exits (1).
- **Demo HelixTest E2E** — `trs://…/demo-bam-to-vcf/…` is the same ImmediateTerminal + QUEUED-hold path as echo stubs. TES/cwltool finished in one poll (`COMPLETE`); HelixTest E2E fail-level 1 requires a non-terminal first `/status`. Not institute evidence.
- **ferrum+infra** — `make up-pilot-local` pulls postgres/MinIO/Keycloak/nginx before `up --pull never`, so GitHub-hosted runners no longer die on missing third-party images.
- **TES smoke job name** — CWL `COMPLETE` is the CI bar. TinyGermlineHC Cromwell on nested Docker is a warning unless `SMOKE_REQUIRE_GERMLINE_COMPLETE=1`.
- **Release Docker context** — `deploy/Dockerfile.gateway` and `Dockerfile.gateway-monorepo` copy `profiles/meta` so `ferrum-meta-connect` `include_str!` compiles. Tag `v0.3.1` GitHub Release failed on the offline bundle without this.
- **JWKS round-trip test** — skip when sibling `ga4gh-infra/docker/secrets/broker_rs256.pem` is absent (GitHub clone has no secrets). Hosted `make prove` no longer hard-fails on a missing PEM.

### Added

- **Pi-class MinION chain** — `deploy/scripts/ci-minion-field-chain-e2e.sh` / `make minion-chain`: edge gateway with a memory cap, simulated POD5 stubs into a watch folder, `ferrum ingest watch`, DRS `ont_metrics`, then HelixTest `--mode ferrum-africa --africa-profile ont`. Not USB, not MinKNOW, not a real Pi. Africa CI job `africa-ont` runs the chain.
- **Metadata Store UI** — Ferrum-Web `/metadata`: submission list, version diff, edit with inline `details.issues`, DRS `metadata_ref` attach on object detail. Enable `[metadata_store]` (on in `deploy/configs/local.toml` / `pilot.toml`). Not a second schema store; GHGA/EGA remain exports.
- **SPDX on first-party `.rs`** — that release recorded `BUSL-1.1`. The identifier is now `// SPDX-License-Identifier: Apache-2.0`. CI workflow `spdx.yml`. Not a full REUSE.toml BOM.
- **Committed OpenAPI dump** — `docs/openapi/ferrum.openapi.json` from utoipa (`make openapi`). Implementation map of this gateway. **Source of truth for GA4GH products remains each standard’s published OpenAPI** ([docs/GA4GH.md](docs/GA4GH.md)). Not a replacement spec; not certification.
- **Beacon v2 boolean body** — `/query` includes official `responseSummary.exists` and required `meta` fields (`beaconId`, `returnedGranularity`, `receivedRequestSummary`). `response.exists` remains for older clients.
- **ferrum+infra HelixTest** — scheduled/dispatch workflow `.github/workflows/helixtest-ferrum-infra.yml` (`make up-pilot-local`, no skip-as-green).
- **`ferrum meta export`** — default lists live DRS objects (`drs_id` / checksums). `--starter` writes the canned GHGA/EGA fixture. Empty node → `files: []`, not a fake submission.
- **[docs/GOVERNANCE.md](docs/GOVERNANCE.md)** — one maintainer, no escrow.

### Changed

- **Clone path** — README Quick Start leads with `make eval` (`require_auth=true`, HS256). `make up` stays NON-PILOT. Images: GHCR `:edge`, not GitHub Release tag `v0.3.1` Docker.
- **HelixTest pin** — `HELIXTEST_SHA=4a10e12` (infra broker service-info is Level 0 so `--fail-level 2` is reachable). Last tag remains `v0.1.2`.

### Added

- **[docs/COMMERCIAL.md](docs/COMMERCIAL.md)** — how to request a written commercial license. Four products, no combo SKU. Not a signed grant in-repo.

## [0.3.1] - 2026-08-16

Patch so Ferrum-GA4GH-Demo can pin **stock** Ferrum (no `vendor/ferrum-overlay`). Crate versions match tag `v0.3.1`.

### Fixed

- **WES/TES honesty** — no synthetic QUEUED/RUNNING poll delay; TES state is reported as-is.
- **Residency hash** — audit timestamps hashed at microsecond Zulu so Postgres `chain_valid` matches stored `timestamptz`.

### Added

- **`ferrum meta export --profile ghga|ega`** — starter LinkML bundles (validate with ferrum-meta).
- **Solum pin** — `SOLUM_TAG=v0.1.0` in `VERSIONS.lock` for fail-closed `[solum]`.
- **`make prove`** — workspace tests without Docker (same command as CI). Live stack remains `make up`.

### Changed

- **ga4gh-infra pin** — `GA4GH_INFRA_REF=ga4gh-infra-v0.2.3` (`613bd14`).

## [0.3.0] - 2026-08-15

Institute-trust / fail-closed cut. Sibling pins: HelixTest `v0.1.1`, `ga4gh-infra-v0.2.2`. This is **not** a retag of `[0.2.0]` (Africa resilience, 2026-06-11, already on origin).

### Added

- **Gateway image variants** — GHCR publishes `full` (`:<sha>`), `edge` (`:<sha>-edge`), and `edge-infra` (`:<sha>-edge-infra`). `deploy/Dockerfile` accepts `FERRUM_VARIANT` / `TARGETARCH` (amd64 + arm64 musl). Local builds: `./scripts/build-variant-image.sh`. See [IMAGE-VARIANTS.md](docs/IMAGE-VARIANTS.md).
- **Nightly HelixTest auth-on** — [`.github/workflows/helixtest-pilot-auth.yml`](.github/workflows/helixtest-pilot-auth.yml) runs on a schedule (and `workflow_dispatch`) against `deploy/configs/pilot.toml` (`require_auth=true`), HelixTest stubs off, `HELIXTEST_SKIP_AUTH` unset. Evidence is TES/WES token-protected 401/2xx, not HMAC-on-public-DRS.

### Fixed

- **Release Intel Mac** — `release.yml` runs `rustup target add` for the matrix target so `x86_64-apple-darwin` builds on `macos-latest` (arm64).
- **Release SBOM** — `cargo cyclonedx` 0.5.9 uses `--override-filename` (no `--workspace` / `--output-file`).
- **Release Helm artifact** — `package_release_bundle.sh` copies `ferrum-helm-*.tgz` to the repo root so `SHA256SUMS.txt` can include it.

### Security

- **Fail-closed defaults** — `auth.require_auth` defaults to true; Passport admin and federation admin routes stay gated when auth is off; visa roles use exact match (not `str::contains`); JWT `aud` is honored when configured; CORS does not treat empty origins as `*`.
- **TES Docker volumes** — client `volumes` are rejected unless `FERRUM_TES_ALLOWED_BIND_PREFIXES` (or WES work-dir prefix) allowlists the host path. `..` is refused.
- **WES Slurm** — `workflow_url` and work dirs are POSIX-quoted; newlines/NUL refused. `ferrum_backend=lsf` returns an error (LSF is not implemented).
- **htsget honesty** — region queries (`referenceName`/`start`/`end`/POST `regions`) return 400 instead of a whole-file ticket.
- **ADS** — client `X-ADS-Base-URL` is ignored on DRS; gateway ADS proxy no longer honors a client override. SSRF checks include IPv6 ULA/link-local/mapped addresses and DNS resolution.
- **HelixTest stubs** — TES `hello-tes` output and WES synthetic `trs://` / checksum-shaped outputs require explicit `FERRUM_TES_HELIXTEST_STUB` / `FERRUM_WES_HELIXTEST_STUBS` (demo compose only). CI no longer rewrites HelixTest expected hashes.

### Changed

- **Docs / CI** — README, COMPLIANCE, [OPERATOR-TRUST.md](docs/OPERATOR-TRUST.md), and HelixTest workflow describe demo vs pilot honestly (no AES-256-GCM / TLS-enforced claims; Crypt4GH is ChaCha20-Poly1305; TLS is operator proxy). Workflow renamed to Demo lifecycle. CodeQL on PRs; dependency-review fails the job; Dependabot **disabled**; Helm chart 0.2.0; MinIO image pinned; `rust-toolchain.toml` 1.91.1.
- **Build** — `ferrum-discovery` vendors GA4GH Service Info types (Apache-2.0). Optional `ga4gh-clearinghouse` is a git pin (`ga4gh-infra-v0.2.2`) so default `cargo build` does not need a sibling checkout.
- **HelixTest pin** — `HELIXTEST_REF=v0.1.1`. **ga4gh-infra pin** — `GA4GH_INFRA_REF=ga4gh-infra-v0.2.2` (`e43bf08…`; Docker Release vendors `docker/vendor`).
- **Audit** — residency append failures are logged (`append_warn`); provenance `record_derived_from` errors are warned, not dropped.

### Security

- **Auth fail-closed** — invalid/expired/unconfigured Bearer returns 401; empty-secret HS256 JWT fallback removed; Passport visas are verified (JWKS RS256/ES256 or HS256 `jwt_secret`) or dropped. When `require_auth` is on: Passport admin, TES mutating/list/get, federation mutating/proxy, TRS `/internal/register`, WES cost endpoints, and anonymous WES run reads are gated. Cohorts ignore spoofable `x-owner-sub`. Demo/`require_auth=false` is unchanged.
- **Crypt4GH proxy** — object id from `/objects/{id}/stream`; pubkey present but cannot rewrap → 400/403/502 (no ciphertext passthrough); tokio mpsc instead of std mpsc busy-spin.
- **Storage keys** — `validate_object_key` rejects `..` (slashes in `drs/{ulid}` still allowed). Encrypted DRS stream rejects HTTP Range.

### Fixed

- **CI / demo auth** — Africa Conformance and `ferrum demo start --edge` (CLI and gateway) set `FERRUM_AUTH__REQUIRE_AUTH=false` explicitly (NON-PILOT). Ingest honors that env override. Linux clippy `unnecessary_cast` on `statvfs` fields allowed for portable libc types.
- **VCF Beacon index** — stream-parse local VCF (plain or gzip, 50 MiB cap) and batch INSERT (256) instead of `read_to_end` + per-row writes.
- **Residency audit queries** — time/requester filters run in SQL; full-table fetch remains only for chain verify.
- **Edge `sync_push`** — multipart uses a file stream; chunked resume reads 256 KiB with seek (not the whole object in RAM).
- **Service registry** — listing cached 60s process-wide; register invalidates. Avoids re-list on every ADS resolve.
- **Provenance graph** — DRS/WES node details loaded with two `ANY($1)` queries instead of one query per node.
- **S3 `put_file`**, SQLite pathogen SQL without `$1::text`, WES `nfl` kind map, in-memory zstd only ≤ 8 MiB, chunk upload appends from spool `TempPath`.
- **htsget region queries** — region parameters are **rejected** (HTTP 400). An earlier unreleased note that tickets silently covered the whole object was reversed; that behaviour was unsafe to present as htsget 1.3 slicing.
- **TES noop outputs** — COMPLETE tasks with no declared outputs expose a downloadable `url` (`/ga4gh/tes/v1/demo/echo-output`, the bytes `hello-tes` plus a newline) so HelixTest L2 checksums do not depend on a stale local file.
- **WES HelixTest scatter/gather** — `trs://test-tool/scatter-gather` stub outputs include `scatter_result` (same pattern as echo / demo-bam-to-vcf).
- **Revocation DB errors treat as revoked**; ADS `X-ADS-Base-URL` SSRF-checked; TES Slurm `--wrap` escaped; Passport key fail → unconfigured router; mutex poison `into_inner`; `/health` NTP/statvfs 15s cache; POSIX I/O pool default 2–8 threads; `/view` 2 MiB cap; bandwidth uses real elapsed ms.

### Changed

- **Tokio** — library crates pin workspace features (`macros`, `rt`, `rt-multi-thread`, `sync`, `time`, `fs`, `io-util`, `net`; WES/TES also `process`) instead of `features = ["full"]`. Gateway, CLI, and security-tests still use `full`.
- **`FerrumError::Internal`** — no longer `#[from] anyhow`; typed errors must be mapped explicitly.
- **Workspace** — `ferrum-discovery` is a workspace member.
- **CI cargo-deny** — clone `ga4gh-infra` and run `cargo deny` on the runner (Docker action could not see sibling path deps).
- **Public docs hygiene** — removed `docs/internal/` and `docs/portfolio/` from the public tree (ops/pilot/marketing drafts); Metadata Store roadmap lives at [METADATA-STORE-ROADMAP.md](docs/METADATA-STORE-ROADMAP.md).

### Removed

- **`DatabaseKeyStore`** stub (always `Ok(None)` / not implemented).
- **`ferrum-drs` `bam-lazy-ingest`** feature (compiled in CI, never called from ingest).

### Known remaining (audit follow-ups)

Not in this cut; still worth tracking:

- **htsget `index_status=ready`** is metadata only — no `.bai`/`.tbi` is built.
- **Clearinghouse Passport validation** still uses `block_in_place` / `block_on` on the request path.
- **Multipart ingest** can still buffer the whole file before `max_upload_bytes` (chunked spool exists).
- **S3 `append_bytes`** is still get + rewrite (LocalStorage uses `O_APPEND`).
- **Vendored `crypt4gh`** unwraps on decrypt of untrusted ciphertext (`[patch.crates-io]`).
- **TES Docker socket** remains env-gated (`FERRUM_TES_DOCKER_MOUNT_SOCKET`); not mounted by default.
- Hygiene: Postgres/SQLite query duplication; federation `PeerRateLimiter` never evicts; TES `get_task` N+1; CLI i18n and WES `sanitize_work_dir` still `allow(dead_code)`.
- **Bus factor 1** — cannot be fixed in code.


### Added

- **Metadata Store M2** — versioning (`version` / `content_sha256` / history table), `If-Match` concurrency, `GET .../versions`, DRS attach/detach `PUT /api/v1/metadata/objects/{id}/metadata_ref`; see [METADATA-STORE.md](docs/METADATA-STORE.md).
- **Metadata Store (M0/M1, optional)** — `[metadata_store] enabled` / `FERRUM_METADATA_STORE__ENABLED`; `/api/v1/metadata/submissions` PUT/POST/GET/list over existing `metadata_submissions`; ADR-025; [METADATA-STORE.md](docs/METADATA-STORE.md); plan [METADATA-STORE-ROADMAP.md](docs/METADATA-STORE-ROADMAP.md).
- **H5 managed single-tenant note** — customer-runbook: one hosted deployment = one tenant (no shared multi-tenant DRS schema in H5).
- **H4 Kenya Edge links** — FIELD-REGULATORY / FIELD-SYNC-QUEUE / FIELD-AUTH-OFFLINE point at Solum `kenya-dpa` offline sync policy (PROVISIONAL; fail-closed transfer).
- **H3 subject bridge constants** — `SOLUM_SUBJECT_METADATA_KEY` / `SOLUM_PURPOSE_METADATA_KEY` locked to Solum ADR 0003; runbook notes Patient.id auto subject-link.
- **H2.1 Teeth** — optional Solum sidecar consent checks (`[solum]` / `FERRUM_SOLUM__*`): bound DRS byte access and WES `POST /runs` fail-closed unless `GET /v1/consent/status` returns `granted`; see [customer-runbook.md](docs/customer-runbook.md).
- **H2 WES fail-closed** — when `FERRUM_AUTH__REQUIRE_AUTH` is enabled, anonymous WES list/submit/cancel/resume/status/log/tasks return **401**; `require_auth_enabled()` helper; pilot compose `FERRUM_AUTH__ISSUER` aligned to public broker URL; customer-runbook notes on visas + issuer mismatch.
- **Phase B guided-pilot pack** — `deploy/configs/pilot.toml` (`require_auth=true`); auth/compute honesty in [customer-runbook.md](docs/customer-runbook.md); intended sibling tags documented in `VERSIONS.lock` (`GA4GH_INFRA_TAG` / `HELIXTEST_TAG`).
- **Pilot demo stack (P3–P9, P5)** — `make up-tes`, `make seed-pilot`, `make smoke-pilot`; TinyGermlineHC smoke (Linux CI hard-fails; Mac soft-warns); cohort/analysis wizard auto-fill for shared ref+truth; WES run `tags` and UI links to cohort/sample; Data Browser workspace filter and seed hints; Crypt4GH demo wiring (`crypt4gh-keys` volume, `ferrum-node-keygen`, encrypt round-trip in `test-tes` / `smoke-pilot`); `seed-pilot-remote.sh` for Fly enrichment.
- **CI** — Docker TES + pilot smoke job; crates.io flake retries and `rust-deps` cache; init musl keygen fix for Alpine.

### Changed

- **ECOSYSTEM Demo cross-link** — document `FERUM_SRC` / `FERRUM_SRC` alias and Demo `make smoke-evidence` / COVERAGE.
- **Docs / README** — Demo defaults called out as NON-PILOT (`require_auth=false`, TES noop); `HELIXTEST_SKIP_AUTH` documented as CI convenience; first-release checklist Phase B updates.
- **UI** — Context-aware Crypt4GH upload hints (local keys missing vs hosted pilot); guided empty-state hints on Workflows and Dashboard.
- **Phase 7 — Ecosystem alignment (T7)** — [FIELD-ECOSYSTEM.md](docs/FIELD-ECOSYSTEM.md), [FIELD-GA4GH-DEMO-PI.md](docs/FIELD-GA4GH-DEMO-PI.md), FIELD ecosystem docs; CLI field i18n strings; `ci-field-ecosystem-e2e.sh`; ADR-024.
- **Phase 6 — Operations & resilience (T6)** — `ferrum backup create|restore|verify`; `[ops] verify_checksums_on_startup`; systemd unit + logrotate; [FIELD-OPS.md](docs/FIELD-OPS.md), [FIELD-REGULATORY.md](docs/FIELD-REGULATORY.md); ADR-023; ARM64 50 MB hard gate; `ci-field-ops-e2e.sh`.
- **Phase 5 — Analysis pipeline (T5)** — `[pipeline]` config; post-ingest htsget + Beacon VCF hooks; `ferrum pipeline qc|index-beacon|htsget-status|forward-wes`; `ferrum reference install-field-bundle`; [FIELD-ONT-BASECALLING.md](docs/FIELD-ONT-BASECALLING.md), [FIELD-BEACON-INDEX.md](docs/FIELD-BEACON-INDEX.md); ADR-022; `ci-field-pipeline-e2e.sh`.
- **Phase 4 — Sync & federation (T4)** — `sync_queue` table; `ferrum sync status|enqueue|push|export`; hub multipart push + chunked resume; DUO/consent enqueue filter; sneakernet export; `/api/v1/sync/*`; ga4gh-infra registration on push; [FIELD-SYNC-HUB.md](docs/FIELD-SYNC-HUB.md); ADR-021; `ci-field-sync-e2e.sh`.
- **Phase 3 — Auth & long offline (T2 hardened)** — 7-day JWKS cache + `jwks_file` offline validation; field roles (`ferrum:collector`, `ferrum:analyst`, `ferrum:sync_operator`); `edge_operator_accounts` + `ferrum auth account/login`; JWKS in update bundles; clock skew on `/health`; installer CI smoke; [FIELD-AUTH-OFFLINE.md](docs/FIELD-AUTH-OFFLINE.md); ADR-020.
- **Phase 2 — Metadata & provenance (T3)** — `metadata_ref` on `drs_objects`; `metadata_submissions` table; ferrum-meta validation at ingest (`ferrum_meta` on register/ONT); pathogen + H3Africa profiles in `ferrum-meta-connect`; `ferrum meta init|import`; provenance on ONT ingest (`collection_recorded` residency audit); `ferrum ingest watch --meta-bundle`; schema sync script `scripts/sync-ferrum-meta-schemas.sh`.

## [0.2.0] — 2026-06-11 — Africa resilience release

### Added

- **GISAID metadata at ingest** — optional `gisaid_metadata` on `/api/v1/ingest/register`; stored on `drs_objects.gisaid_metadata`; outbreak activation returns `gisaid_warnings` when `gisaid_auto_package` objects lack required fields; `ferrum outbreak package` reads stored metadata.
- **CLI localisation** — `FERRUM_LANG=fr|de` for Ferrum CLI user-facing strings; documented in [AFRICA-DEPLOYMENT.md](docs/AFRICA-DEPLOYMENT.md).
- **RO-Crate completeness** — exports include `ont_metrics`, `pathogen_annotations`, and WES `reference_genome` when present.
- **Beacon v2 `$schema`** — all Beacon responses include `meta.$schema`; `/info` and `/service-info` advertise `PathoGenFilter` in `filteringTerms`.
- **Email operations** — [docs/OPERATIONS.md](docs/OPERATIONS.md) and `scripts/check_email_auth.sh` for SPF/DKIM checks on `synapticfour.com`.
- **ARM64 CI** — `build-arm64` job compiles `aarch64-unknown-linux-gnu` release build (Raspberry Pi / ARM server smoke check).
- **Demo start hardening** — 30s production service wait, Laptop Mode fallback, `--force-production` flag.
- **Table security** — PostgreSQL RLS on governance tables; residency audit HTTP filtering for non-admin callers; [COMPLIANCE.md](docs/COMPLIANCE.md) sensitive-table section.
- **`ferrum-reference` crate** — Pluggable reference genome registry (`reference_genomes` table); `/api/v1/references` HTTP API; WES `REFERENCE_MISMATCH` warnings; Beacon `meta.referenceGenome`.
- **HelixTest Africa mode** — `--mode ferrum-africa --africa-profile {offline,ont,outbreak,federation,all}` (opt-in; standard `--mode ferrum` unchanged).
- **Docs** — [REFERENCE-GENOMES.md](docs/REFERENCE-GENOMES.md); Africa Mode in [HELIXTEST-INTEGRATION.md](docs/HELIXTEST-INTEGRATION.md); reference genomes section in [AFRICA-DEPLOYMENT.md](docs/AFRICA-DEPLOYMENT.md); ADR-016 in [DECISIONS.md](DECISIONS.md).
- **CI** — `.github/workflows/africa-conformance.yml` (additive Africa HelixTest profiles).
- **`ferrum-federation` crate** — P2P federated Beacon fan-out (`FerrumPeer`, `FederationConfig`, rate limits); `GET /ga4gh/beacon/v2/g_variants?federate=true`.
- **Bandwidth-adaptive DRS** — `BandwidthMonitor`, `transfer_checkpoints`, `resume_token` on access, optional `Content-Encoding: zstd` on low-bandwidth streams.
- **Solar/battery mode** — `PowerMonitor`, `FerrumPowerMode`, emergency checkpoint at `~/.ferrum/CHECKPOINT`, concurrency limits via gateway middleware.
- **Data residency audit** — Chained `residency_audit` table; `GET /api/v1/audit/residency` and `/verify`; append-only triggers.
- **Docs** — [FEDERATION.md](docs/FEDERATION.md), [DATA-RESIDENCY-AUDIT.md](docs/DATA-RESIDENCY-AUDIT.md); Africa sections in [AFRICA-DEPLOYMENT.md](docs/AFRICA-DEPLOYMENT.md); ADR-014/015 in [DECISIONS.md](DECISIONS.md).
- **`ferrum-ont` crate** — ONT types (`OntFormat`, `OntIngestRequest`, `OntQualityMetrics`), validation, DRS field mapping; synthetic POD5 stub for tests.
- **`POST /api/v1/ingest/ont`** — Multipart Nanopore ingest (POD5/FAST5/BLOW5/FASTQ); stores `drs_objects.ont_metrics` and `pathogen_annotations`.
- **Multi-pathogen Beacon** — Optional `organism`, `amrGene`, `serotype`, `minQscore` filters; schema [`crates/ferrum-beacon/schemas/pathogen-extension.json`](crates/ferrum-beacon/schemas/pathogen-extension.json); human genomics queries unchanged without pathogen fields.
- **Outbreak Mode** — `[outbreak]` config, `/api/v1/outbreak/{activate,deactivate,approve-download}`, `outbreak_audit` table, CLI `ferrum outbreak package`.
- **WES template** — [`tools/workflows/ont-qc.wdl`](tools/workflows/ont-qc.wdl) (NanoStat/NanoPlot QC workflow stub).
- **Docs** — [OUTBREAK-MODE.md](docs/OUTBREAK-MODE.md); Nanopore / multi-pathogen / outbreak sections in [AFRICA-DEPLOYMENT.md](docs/AFRICA-DEPLOYMENT.md); ONT section in [INGEST-LAB-KIT.md](docs/INGEST-LAB-KIT.md); ADR-013 in [DECISIONS.md](DECISIONS.md).
- **`ferrum-embed` crate** — Embedded SQLite + local storage backends for offline-first / Laptop Mode deployments (`EmbedMode`, `SqliteStorage`, `PostgresStorage`, `Database` trait).
- **`[africa]` config profile** — `offline_first`, `max_memory_mb`, `sqlite_path`, `objects_path`; `FERRUM_OFFLINE=1` env shortcut.
- **Laptop Mode quickstart** — `ferrum demo start --offline` (CLI + gateway); auto-fallback when PostgreSQL is unavailable.
- **Native laptop binary** — `./scripts/build-laptop-native.sh` (auto OS/CPU, profile `release-laptop`, `--features laptop`); GitHub Releases ship this optimized single binary.
- **Laptop Mode E2E** — `deploy/scripts/ci-laptop-demo-e2e.sh` (CI job `test-laptop-mode`): health, DRS ingest, metadata, `/stream` round-trip via `ferrum demo start --offline`.
- **Local HelixTest** — `deploy/scripts/run-helixtest-local.sh` (Docker stack + core or `--full` suite).
- **Startup hardening** — Auth endpoint probes wrapped in 5s timeout; non-fatal in offline-first mode.
- **Memory cap** — Optional `africa.max_memory_mb` with Linux VmRSS monitoring.
- **Docs** — [docs/AFRICA-DEPLOYMENT.md](docs/AFRICA-DEPLOYMENT.md); deployment README Laptop Mode section.
- **CI** — `test-laptop-mode` job (`cargo test -p ferrum-embed` with network namespace isolation where available).
- **`install.sh --offline`** — Install from local build or offline bundle without GitHub/network calls.

### Fixed

- **Demo init / partial DB volumes** — `deploy/scripts/init-demo.sh` records applied migrations in `_ferrum_init_migrations`, bootstraps from `_sqlx_migrations` or existing schema, and skips destructive re-apply on re-init; only pending `.up.sql` files run. Documented in [HELIXTEST-INTEGRATION.md](docs/HELIXTEST-INTEGRATION.md).
- **CI** — `cargo fmt` drift; laptop-mode job falls back when `unshare --net` is unavailable on GitHub runners; E2E script invoked with `bash`; Clippy fixes across workspace.
- **ONT ingest API** — response includes `drs_object_id` alias alongside `object_id` for HelixTest Africa ONT profile.
- **DRS GET** — `ont_metrics` included on object metadata when present (laptop/SQLite and Postgres).
- **WES → TES** — Cancel uses **`POST …/tasks/{id}/cancel`** (Ferrum TES route), not `…:cancel`.
- **DRS /stream** — `storage.get` **NotFound** maps to **404** (not opaque 500).
- **Gateway / DRS** — Object storage init merges **`FERRUM_STORAGE__*`** env; **`minio`** backend treated like **`s3`**; DRS router registers **`/stream`** before **`/objects/:object_id`**.

### Changed

- **Docs** — [docs/README.md](docs/README.md): licensing/compliance; [docs/GA4GH.md](docs/GA4GH.md): GA4GH interoperability guidance.

## [0.1.0] and earlier

### Added

- **MII Connect** — `ferrum mii sync-manifest` regenerates `profiles/mii/manifest.json` from pinned FHIR NPM packages (`profiles/mii/sync-spec.json`), with optional cache under `profiles/mii/package-cache/` and `package_sha256` per package. Library support in `ferrum-mii-connect::sync` (StructureDefinition extraction from `.tgz`). Docs: [docs/MII-CONNECT.md](docs/MII-CONNECT.md), [SECURITY.md](SECURITY.md) (supply-chain note).
- **TES Docker (Bollard)** — `CreateTaskRequest.volumes[]` → **`HostConfig.Binds`**; optional **`FERRUM_TES_DOCKER_*`** env (`MOUNT_SOCKET`, `CLI_HOST_PATH` + `CLI_CONTAINER_PATH`, `NETWORK_MODE`, `EXTRA_HOSTS`, `PLATFORM`). **`deploy/Dockerfile.gateway`**: build-arg **`FERRUM_GATEWAY_FEATURES`** (e.g. `tes-docker`).
- **Gateway** — Cargo feature **`tes-docker`** → enables **`ferrum-tes/docker`** for daemon-backed TES without changing default builds.
- **WES → TES (opt-in)** — Env **`FERRUM_WES_TES_WORK_HOST_PREFIX`**, **`FERRUM_WES_TES_CONTAINER_WORKDIR`**, **`FERRUM_WES_TES_WDL_BASH_LAUNCH`**, **`FERRUM_WES_TES_NEXTFLOW_FILE_LAUNCH`**; default task shape **unchanged** when unset. **`FERRUM_WES_WORKFLOW_URL`** in task env for shell modes.
- **DRS /stream observability** — Response header **`X-Ferrum-DRS-Stream-Path`** (`plaintext` | `crypt4gh_decrypt`); structured logs (`target: ferrum_drs::stream`, `drs.stream.started` / `drs.stream.finished`, byte counters). See [docs/PERFORMANCE-CRYPT4GH.md](docs/PERFORMANCE-CRYPT4GH.md).
- **Demo / CI** — Seeded DRS object **`microbench-plain-v1`** (4096 B, deterministic SHA-256, MinIO `s3` backend) from **`deploy/scripts/init-demo.sh`**; **`deploy/scripts/ci-drs-microbench-stream.sh`**; **`GATEWAY_PUBLIC_URL`** for init (`deploy/docker-compose.yml`). Conformance workflow runs the microbench script before HelixTest.
- **Docs** — [docs/PERFORMANCE-CRYPT4GH.md](docs/PERFORMANCE-CRYPT4GH.md), [docs/WES-WORKFLOW-ENGINES.md](docs/WES-WORKFLOW-ENGINES.md); TES long-run / workdir section in [docs/TES-DOCKER-BACKEND.md](docs/TES-DOCKER-BACKEND.md).
- **WES** — Treat **`NFL`** as **Nextflow** (`workflow_type`) alongside `nextflow` / `nxf` (direct, Slurm, and TES paths).
- **DRS** — `jsonb_to_core_access_url_for_listing` in `access_url` (single place for `GET object` access methods); integration test `tests/access_url_get_access_regression.rs`; utoipa descriptions align **`GET .../access`** (JSON, presign fallback) vs **`GET .../stream`** (binary).
- **Docs** — [docs/TES-DOCKER-BACKEND.md](docs/TES-DOCKER-BACKEND.md) / [docs/GA4GH.md](docs/GA4GH.md): “Nested container execution / Host path contract” and **WES→TES** opt-in env (`FERRUM_WES_TES_*`, `FERRUM_TES_DOCKER_*`).
- **Docs** — [docs/BUSINESS-MODEL.md](docs/BUSINESS-MODEL.md): open-core / BUSL guidance, alignment with [Ferrum Lab Kit](https://github.com/SynapticFour/Ferrum-Lab-Kit) business model, differentiated commercial paths; cross-links from [docs/COMPLIANCE.md](docs/COMPLIANCE.md) (intro + contact section) and [CONTRIBUTING.md](CONTRIBUTING.md).
- **Tests:** `ferrum-drs` `api_v1` (structured error JSON + register JSON deserialization); `ferrum-core` `IngestConfig::effective_max_upload_bytes`.
- **Web UI:** Data Browser **Upload file** uses `/api/v1/ingest/upload` (optional Crypt4GH); works when UI is served from the gateway and DRS + storage are configured.
- **Lab Kit ingest API (`/api/v1/ingest`)** — `POST …/register` (URL + existing-object registration), `POST …/upload` (multipart, optional Crypt4GH via Ferrum node key), `GET …/jobs/{id}` with **structured JSON errors** (`code`, `message`, optional `details`). Jobs table `drs_ingest_jobs` + optional **`client_request_id`** idempotency. Config: `[ingest]` (`default_encrypt_upload`, optional `max_upload_bytes`). Gateway wires **local object storage** when `storage.backend` is not `s3` (default dir `./ferrum-blobs` or `storage.base_path`). See [docs/INGEST-LAB-KIT.md](docs/INGEST-LAB-KIT.md).
- **`ferrum_crypt4gh::encrypt_bytes_for_pubkey`** — encrypt small blobs for at-rest ingest using the node public key.
- **`ferrum-storage` crate** — `ObjectStorage`, `LocalStorage`, `S3Storage` (moved out of `ferrum-core`). In-memory `put_bytes` uses S3 multipart from **5 MiB** with bounded concurrency; **`S3Storage::put_file`** streams large **on-disk** uploads (**8 MiB** threshold, **64 MiB** parts, parallel parts, abort incomplete multipart on error). Optional **`opendal`** feature: `OpenDalStorage` for many backends (see [docs/STORAGE-BACKENDS.md](docs/STORAGE-BACKENDS.md)).
- **PostgreSQL pool tuning** — `database.min_connections`, `acquire_timeout_secs`, `idle_timeout_secs`, `max_lifetime_secs`; default `max_connections` scales with `available_parallelism` (clamped 10–100). SQLite pools get acquire timeout.
- **DRS streaming backpressure** — Plaintext `GET …/stream` uses a **bounded channel** and read timeout; Crypt4GH path keeps bounded decrypt→HTTP channel with client send timeout.
- **Graceful shutdown** (gateway) — `503` + `Retry-After` for new DRS stream requests during drain; in-flight stream tracking; `FERRUM_DRAIN_TIMEOUT_SECS` (default 300).
- **Optional build features** — `ferrum-core/libdeflate` (re-exports `noodles_bgzf` for faster BGZF; needs system libdeflate); `ferrum-beacon` feature to pull `libdeflate` through core.
- **`ferrum-bench`** — Criterion benchmarks (compile with `cargo bench -p ferrum-bench --no-run`); CI job `bench-and-features` compiles benches and optional features.
- **Docs** — [PERFORMANCE.md](PERFORMANCE.md), [docs/STORAGE-BACKENDS.md](docs/STORAGE-BACKENDS.md), [docs/TES-DOCKER-BACKEND.md](docs/TES-DOCKER-BACKEND.md) (TES Docker/Podman, nested `docker run`, DRS access vs stream).
- TB-scale hardening (Lesson 3): dedicated Rayon pool for blocking POSIX filesystem I/O (`ferrum_core::io::posix`, tunable via `FERRUM_POSIX_IO_THREADS`); `LocalStorage` put/delete/exists/size and Crypt4GH `LocalKeyStore` key file reads use it instead of Tokio’s default blocking pool. TES SLURM backend logs a one-time warning when GNU libc &lt; 2.24 (slow `fork`-based process spawn on some clusters).
- Crypt4GH / hot path: **`Bytes`**-based header rewrap and related throughput-oriented refactors (see crate benchmarks).
- Initial implementation of all GA4GH services (DRS, WES, TES, TRS, Beacon v2, Passports).
- Transparent Crypt4GH encryption layer with header re-wrapping (O(1) per download).
- WES support for Nextflow, CWL, WDL, Snakemake.
- Beacon v2 with three access tiers.
- Single-command demo deployment (Docker Compose, Makefile, init script).
- Helm chart and Ansible playbooks for production and HPC.
- GitHub Actions CI (test, clippy) and release workflows (multi-arch binaries).
- Install script (`install.sh`) for macOS and Linux.
- Documentation: README, ARCHITECTURE, INSTALLATION, CRYPT4GH, GA4GH, WORKFLOWS, CONTRIBUTING, SECURITY, PERFORMANCE, STORAGE-BACKENDS, docs index.
- htsget 1.3.0 ticket/stream integration (tickets refer to DRS `/stream` URLs).

### Changed

- DRS file/batch-path ingest stores **`storage_backend`** from gateway config (`local`, `s3`, …) instead of always `"local"`.
- **`encrypt=true`** on multipart ingest now performs **Crypt4GH encryption** to the node public key before storage (requires `crypt4gh_key_dir` / master key id).

### API stability

- **`/api/v1/ingest/*`** is the supported **versioned** contract for external automation (e.g. Lab Kit). Treat path or response-shape breaks as **semver-major** for consumers relying on this surface.

---

*[← Back to README](README.md)*
