# Engineering Decisions (ADR-lite)

Track important architectural and operational decisions here.

## Template

### YYYY-MM-DD - Decision title

- **Context:** Why this decision was needed.
- **Decision:** What was chosen.
- **Consequences:** Trade-offs, risks, and follow-up actions.

---

### 2027-01-01 - ADR-049: A new node shows nothing to callers who are not signed in

- **Status:** Accepted 2027-01-01.
- **Context:** With `require_auth = true`, objects without a dataset and a workspace could still be listed and read by everyone who reached the node (ADR-030 left that as the default). Uploads have neither unless somebody sets it. So a laboratory that switched sign-in on and uploaded a patient's reads had published them to its network, and the file names with them. The setting that closed the bytes existed, but nobody is told about it, and it left the names open.
- **Decision:** One setting, `auth.anonymous_read` = `none` | `metadata` | `all`. Unset, a node with `require_auth` on decides at its first start: `none` when it holds no objects, `all` when it does. The decision is stored in `drs_node_settings`, so neither the first upload nor a later release changes it. An open node from before says so at every start. `require_passport_for_bytes` keeps its meaning as `metadata` / `all`.
- **Consequences:** Nothing changes for existing nodes and for nodes with sign-in off. Scripts that read from a new node need a token. A public node sets `all`. If the stored decision cannot be read, the node is closed to anonymous callers, not open.
- **Alternatives considered:** Closing every node with the update (rejected: it breaks nodes that publish reference data on purpose, without warning); only documenting the old setting (rejected: a default that publishes patient data is wrong however well it is documented).

### 2026-12-29 - ADR-048: A shared filesystem gets a hard link, not a copy and not the storage path

- **Status:** Accepted 2026-12-29.
- **Context:** ADR-047 made every `drs://` input a URL the engine fetches itself, and rejected pre-staging because a copy at genome sizes is not a cost anyone would accept and because TES never sees Ferrum's run directory. That reasoning holds, but it avoided *Ferrum* copying, not the engine copying: the engine fetches the URL and writes the bytes into its own working directory, so the copy happens anyway wherever the engine runs beside Ferrum. Measured 2026-12-28 on register-only, which makes the cost plain -- a 20 GB file is registered in 0.03 seconds with no copy at all, and then a run writes it out again. At 200 GB that is a copy per run, and "your data stays where it is" stops being true the moment a workflow starts.
- **Decision:**
  1. **Where Ferrum and the engine share a filesystem, the object is hard-linked into the run's input directory** and the engine is given the absolute path of that link (a `file://` URL until 2026-12-29: miniwdl does not read those). A hard link is created in constant time and costs no space, at 4 MB or 200 GB alike. This is not the staging ADR-047 rejected: nothing is read, written or transferred.
  2. **The engine is never given the storage path itself.** `/data/objects/ab/cd/<key>` would let a workflow read every sibling in that tree, and a filesystem path carries none of the per-object authorization DRS applies -- one authorized input would become read access to everything on that disk. The link exposes exactly one file, under a name the run already owns.
  3. **The link restores the filename.** A `/stream` URL ends in `stream`, which broke steps that switch on `.fastq.gz` (reported 2026-12-28). The link is named after the object.
  4. **It is off unless the operator declares the roots it may be used for.** Ferrum cannot check that the engine's mount is read-only, that the run directory is not shared with work from someone else, or that a link is not followed somewhere it should not be. Those are deployment facts, so the operator states them; a global on/off would be a promise Ferrum cannot keep.
  5. **Crypt4GH objects keep `/stream`.** At rest they are ciphertext under the node key, so a link hands over bytes no workflow can read. Crypt4GH is this ecosystem's default (ADR-041), so most runs are untouched by this decision -- it earns its keep on plaintext and registered inputs.
  6. **The URL stays the fallback, always.** Another device, a non-local backend, TES, a cluster without a shared mount, or the opt-in unset: the run proceeds exactly as ADR-047 describes. Nothing here is a new way for a run to fail.
  7. **Authorization is unchanged.** A link is made only after the same `ObjectByteAccess` check ADR-047 point 2 requires, and a quarantined object is refused as before.
  8. **A registered object's size is checked when the link is made.** Handing over a path bypasses `/stream`, and with it the check added on 2026-12-28 that refuses a registered file whose size no longer matches the catalogue. Without this point, the path hand-off would quietly reopen the hole that check closed. It is not a full guarantee: the file can still change after the link is made, because a hard link follows the inode and a registered file belongs to its owner, not to Ferrum.
- **Consequences:** The engine gets real filesystem access to one file and does not pass Ferrum again to read it, so withdrawing access does not reach a run already started -- the same property a presigned URL has, and the reason both are scoped to one object. A hard link keeps the bytes alive until the run directory is removed even if the object is deleted meanwhile, which is right for the run and a surprise for an operator counting free space. The biggest gain is on registered objects, where the file is the submitter's own and was never Ferrum's to copy; that is also where point 8 matters most, and where the remaining risk sits.
- **Acceptance:** A link is made only inside a declared root, only for an unencrypted local object, only on the same device, and only after the authorization check; anything else resolves to the URL ADR-047 would have given. A registered object whose size has changed refuses the run rather than linking. Counter-proofs hold that removing the root check, the encryption check or the size check each turns exactly one test red.

### 2026-12-28 - ADR-047: A workflow reads a stored object through a short-lived capability, not a Passport

- **Status:** Accepted 2026-12-28. Implements what the documentation already promised.
- **Context:** `docs/WORKFLOWS.md` said WES resolves `drs://` URIs in `workflow_params` "to access URLs (or local paths when using a shared filesystem)", `docs/WES-WORKFLOW-ENGINES.md` said the same, and `docs/GA4GH.md` extended it to a foreign DRS. No code did any of it. The only `drs://` handling in WES was `extract_drs_object_ids_from_json`, which reads ids for provenance edges and leaves the values untouched; the only other mention was a HelixTest stub behind `FERRUM_WES_HELIXTEST_STUBS` that fabricates outputs. So every engine received a `drs://` string it could not open, and `docs/WORKFLOWS.md` admitted exactly that two paragraphs below the promise, for WDL. A workflow could not read the objects stored beside it, which is most of the point of running a workflow engine next to a data repository.
- **Decision:**
  1. **Each `drs://` input becomes a URL the engine fetches itself.** Nothing is pre-downloaded. A staged copy would work only where the engine runs on the same machine, and TES or a cluster never sees Ferrum's run directory; it would also copy a CRAM per run, which at genome sizes is not a cost anyone would accept.
  2. **Resolution runs under the submitter's own authorization, through `ObjectByteAccess`.** The same check DRS `/stream` and an htsget ticket pass (ADR-030 and the byte-access policy). Naming an object id in `workflow_params` is a request for bytes like any other; without this, a workflow input would be a way to read any object whose id you can guess.
  3. **Crypt4GH objects go through `/stream`, which decrypts server-side.** Crypt4GH at rest is this ecosystem's default (ADR-041), so this is the normal case and not an exception. A presigned bucket URL hands over node-key ciphertext, which no workflow can read. A plaintext object on S3 or MinIO still gets a presigned URL, so Ferrum stays out of the data path where it can.
  4. **The engine carries a short-lived capability for one object, not a Passport.** An engine has no Passport, and a file parameter in Nextflow, CWL or WDL is a bare URL with no place for a header, so the capability travels in the URL. It is minted after the check in point 2 has passed and records that decision; it names exactly one object id and expires. It is not a JWT and is not signed with `auth.jwt_secret` -- a token signed with the secret this node validates incoming Passports with would be accepted as a Passport. `drs.workflow_input_secret` signs it; unset, `drs://` inputs are refused and the refusal names the setting.
  5. **A refused input refuses the run.** Not this host, no such object, no Passport, not permitted, nothing shareable: the submission fails with the reason and the URI. Passing the `drs://` on is what happened before, and it produced a failure inside the engine about a file name -- a bad place to learn that an input was never resolvable.
  6. **Quarantine still applies when a capability is used.** The capability stands in for the identity check only. An object can be quarantined after a run is submitted, and withholding its bytes at once is what quarantine is for.
  7. **Amended 2026-12-31: a second form of the link, for what is checked by its ending.** nf-core pipelines name their data in a table of samples and refuse an address that does not end in `.fastq.gz`. In attached tables, and in the parameters of Nextflow runs, the capability therefore stands before the file name instead of behind a question mark. It is the same capability with the same check. The other engines keep the first form: whatever cleans addresses in logs and reports usually drops the query and leaves the path. A plaintext object in a bucket then goes through `/stream` in these two places, because a presigned address ends in its signature.
- **Consequences:** A credential now travels in a URL, so it reaches the engine's logs, a proxy's, a shell history. That is the price of a file parameter having no header, and it is why the capability names one object and expires; an operator who logs full URLs is logging it. Bytes of encrypted objects pass through Ferrum rather than the object store, which costs bandwidth on a small host -- the plaintext presigned path exists so that cost is paid only where decryption requires it. Provenance is unaffected because resolution happens after the provenance scan, which a test pins: resolve first and the scan finds nothing.
- **Acceptance:** `cargo test -p ferrum-drs --lib input_token` holds that a capability for one object does not open another, stops at its expiry, is refused under another node's secret, and cannot have its payload edited; `cargo test -p ferrum-wes --lib drs_inputs` holds that a parameter name is never mistaken for a value, that one refused input refuses the whole run, and that the provenance scan still finds what substitution would remove. `docs/WORKFLOWS.md`, `docs/WES-WORKFLOW-ENGINES.md` and `docs/GA4GH.md` say what is resolved and what is not.
- **Alternatives considered:** **Stage the bytes into the run directory and pass a path** (rejected: it cannot serve TES or a cluster, which is where customers run, and it pre-copies genome-sized files per run). **Pass the stored access method's URL and headers** (rejected: `drs_access_methods.headers` can carry an Authorization, and that credential would end up in the engine's configuration, its logs and its container -- a long-lived credential where a scoped one will do). **Hand the engine the submitter's Passport** (rejected for the same reason, and worse: it is valid for everything that person may do). **A JWT as the capability** (rejected: a JWT-shaped credential invites exactly the confusion with a Passport that the `fwi1.` prefix prevents). **Resolve a foreign DRS now** (deferred, not rejected: the right shape is that the foreign node accepts this node's Passports and Visas, which is a trust chain rather than a list of permitted hosts, and it brings its own question -- without a list, a submitter can make Ferrum fetch an address of their choosing. Until then a foreign `drs://` is refused with a message that says so.)

### 2026-12-28 - ADR-046: WDL runs from its original location, with an engine the operator names

- **Status:** Proposed 2026-12-28.
- **Context:** WES could not run a WDL that imports other files by relative path. The TES launcher downloaded the one file named in `workflow_url` and started Cromwell on the copy, so `../../tasks/x.wdl` pointed nowhere. Published collections are built this way: 81 of the 84 workflows in Theiagen's PHB v5.0.0 use relative imports. The local and Slurm paths had a second problem. They started `java -jar cromwell.jar` inside the run directory, where nothing puts a JAR except a caller's `workflow_attachment`.
- **Decision:**
  1. **The engine gets the original URL or path** and follows imports itself. Over TES this applies only to files with a relative import; every other WDL starts exactly as before.
  2. **The operator names the engine** for local and Slurm runs: `FERRUM_WES_WDL_ENGINE` (`cromwell` or `miniwdl`) and `FERRUM_WES_CROMWELL_JAR`. A run request cannot choose either.
  3. **The JAR path has to be absolute.** An attachment named `cromwell.jar` can no longer be started as code.
  4. **Local Cromwell does not ask a registry for image digests.** The TES launcher already did this, and without a network the lookup fails even when the image is present.
- **Consequences:** Collections run from a URL, or offline from a checkout. Imported files are not covered by `allowed_workflow_sources`; that was already true for `https://` imports. Local WDL runs without `FERRUM_WES_CROMWELL_JAR` are now refused with a clear message. They failed before as well, unless the caller attached a JAR.
- **Alternatives considered:** **Ferrum resolves imports and builds a bundle** (rejected: a second WDL parser to maintain, and both engines already do this correctly). **Accept a ZIP of the workflow as an attachment** (deferred: useful for clients that cannot publish their files, but it adds archive handling to a public endpoint, and nobody has asked for it). **Switch the default to miniwdl** (rejected: it would change running installations).

### 2026-12-24 - ADR-045: Quality control in the field is read, not computed

- **Status:** Accepted 2026-12-24. No code change; it fixes what the lean node is for and what a customer who needs more has to ask for.
- **Context:** A field node holds a Nanopore run and the team wants to know whether the sample is worth keeping and sending. The obvious shape is to run the quality step on the node. Ferrum's workflow engine cannot do that on a lean node and says so plainly: `ferrum-wes` refuses a SQLite pool with "WES requires PostgreSQL". That is not an oversight. The lean node exists to be small -- 19 MB resident measured, SQLite, one container -- on hardware chosen for being cheap and replaceable, and Postgres would add an order of magnitude and a second database to back up on a machine that may be a Raspberry Pi in a room without reliable power. Meanwhile the numbers a field team reads -- read count, quality, length distribution -- are produced by the basecaller itself, and this demo already says so in the Africa path: Ferrum stores basecalled reads, it does not basecall, and the QC numbers are computed outside.
- **Decision:**
  1. **Quality control in the field is read, not computed.** The field node stores the run together with the numbers the instrument produced and makes them visible. It runs no workflow engine and no pipeline.
  2. **Anything that needs a pipeline runs where there is a database.** Assembly, AMR typing and lineage calling happen at the hub, after a sync, on the `compute` profile with Postgres. This is what the field link is for.
  3. **A field node that must compute is a different shape, not a bigger lean node.** For a site that genuinely needs pipeline-grade quality control while offline, the answer is the `full` or `compute` profile with Postgres on hardware that can carry it. `docs/DEPLOYMENT-SHAPES.md` names that shape and its cost so the choice is made deliberately, not discovered.
  4. **The lean node stays WES-free on purpose.** Adding Postgres to `deploy/lean-node` would remove the property it exists to prove.
- **Consequences:** The lean node keeps its size and its single backup. A team with no network for days learns of a bad run only when it reaches the hub -- which is the real cost of this decision, and the reason point 3 exists. The mitigation is that the instrument's own numbers already answer "keep or re-prep" in the field: that is what they are for, and they travel with the run. What we must not do is let the lean node look like it does quality control; the Africa path says what it does, and ADR-045 is why.
- **Acceptance:** `deploy/lean-node` contains no workflow engine and no Postgres; `docs/DEPLOYMENT-SHAPES.md` carries the row for a computing field node with its cost; the Africa limits page states the decision and its reason rather than listing local QC as a gap.
- **Alternatives considered:** **Postgres on the lean node** (rejected: it is the one dependency the shape exists to avoid, and it is the difference between a node a clinic can replace from a drawer and one it cannot). **A SQLite backend for WES** (rejected for now: the engine's state is concurrent by nature, and a half-working engine on a field node is worse than none -- a run that silently stalls in a place with no operator is the failure mode this avoids; if a customer needs it, it is a Ferrum feature with its own ADR, not a deployment switch). **A fixed single-purpose QC step in the gateway, without WES** (rejected as the default: it would recompute what the basecaller already computed, on the node least able to afford it; reconsider only if a customer shows a run whose instrument numbers were not enough).

### 2026-12-19 - ADR-044: Ferrum as building blocks (one released profile per GA4GH standard)

- **Status:** Accepted 2026-12-20. Profiles in v0.5.5 (#282); the v0.5.5 tag published all five single-standard images for amd64 and arm64 (image run 50597961043); Lab Kit picks the smallest image for a selection (Lab Kit #60, #61) and `lab-kit status` passed against a TRS-only gateway on Postgres (on SQLite it fails, as it should).
- **Context:** Ferrum started as a monorepo so that each GA4GH API could also be used on its own, by Synaptic Four products and by other developers who build their own systems. ADR-043 made that possible in the code: the six standard crates depend only on core, storage and Crypt4GH. Releases are still bundles (`drs`, `edge`, `compute`, `full`), and DRS is always compiled into the gateway, so "only TRS" means the full image with the other routes switched off at runtime. The standalone binaries of the standard crates (feature `standalone`) are developer tools: TRS has no authentication, no configuration and no database, and Beacon and WES have no authentication either. A developer who wants one GA4GH API from Ferrum has no released artefact made for that.
- **Decision:**
  1. **Three ways in, in this order.** (a) One released gateway profile and image per standard (points 2 to 6). (b) Ferrum Lab Kit composes them: it picks the smallest released image for the APIs a user selects, adds Postgres only where an API needs it, and checks after start that exactly the selected APIs answer. (c) Libraries on crates.io once their library API has held through one phase (ADR-043 point 6, unchanged).
  2. **DRS becomes a gateway feature (`drs`) like the others.** Features that need DRS imply it: htsget (it reads objects through `ObjectCatalog`, which DRS implements), the Ferrum DRS API (`ferrum-drs-ext`), DRS access policies (`ferrum-drs-policy`), field sync and the DRS x Beacon indexing hook (`drs-beacon`, only where both are built in). `drs`, `edge`, `compute` and `full` keep exactly their current contents.
  3. **New released profiles.** `trs` (TRS 2.0, Postgres), `beacon` (Beacon v2 with federation and reference data, SQLite or Postgres, no DRS; variants are loaded with `ferrum beacon-index`, which reads a VCF into a dataset from the command line and adds no network route), `htsget` (htsget 1.3 with DRS as its object store), `wes` (WES 1.1, Postgres, local executor or an external TES) and `tes` (TES 1.1, Postgres). Images are `ghcr.io/synapticfour/ferrum:<tag>-<profile>`. Passports stay in `full`: the identity plane is ga4gh-infra (ADR-017).
  4. **Each profile keeps the gateway's shared layer.** Authentication (OIDC, Passport and visa checks, external auth), health, service-info, audit sinks, rate limits, CORS, metrics and the per-product OpenAPI document come from the gateway unchanged. The standalone binaries stay developer tools and are not released.
  5. **Contract for developers.** Under `/ga4gh/<product>/<version>` a profile serves only the specification (ADR-042), so a client written against a single-standard Ferrum image works against any conformant implementation. Ferrum's own API (`/api/v1/<product>`) is present only where the profile builds that product's ext crate.
  6. **Proof per profile** (ADR-043 point 5): `cargo tree` has no crate outside the profile (DRS-free profiles have no `ferrum-drs`); a route test shows the profile's endpoints answer and every other product answers 404; HelixTest for exactly that standard; the streaming memory test where DRS is built in. A profile is released only with all four green.
  7. **Documentation.** `docs/BUILDING-BLOCKS.md` lists per standard: the image, the configuration it needs, a minimal Compose file, the OpenAPI document and the CI job that proves it.
- **Consequences:** Developers can take one GA4GH API from Ferrum as a service with the same authentication, audit and conformance proof as the platform. Images get smaller and expose less for single-standard use. Costs: five more CI lanes and image builds per release; gateway code that used DRS state needs feature gates, and the `drs` feature becomes a real switch that tests must cover both ways.
- **Acceptance:** for each of `trs`, `beacon`, `htsget`, `wes` and `tes`: `cargo build -p ferrum-gateway --no-default-features --features profile-<name>` succeeds and passes its four proofs in CI (`deploy/scripts/ci-profile.sh <name>`, matrix job `profile-standard`); `trs`, `beacon`, `wes` and `tes` have no `ferrum-drs` in `cargo tree`; the release workflow publishes the five images; `drs`, `edge`, `compute` and `full` still pass their proofs; no route or published OpenAPI changes for `full` (`make openapi-check`); Lab Kit picks the smallest image for a selection and its post-start check passes for at least one single-standard selection.
- **Alternatives considered:** Releasing the standalone binaries (rejected: each would have to repeat authentication, configuration, audit and health, and they would drift from the gateway); runtime switches only (rejected as the only answer: they hide routes but ship every crate, so size, attack surface and dependency proofs stay those of `full`; they stay available inside `full`); one repository per standard (rejected for now, as in ADR-043).

---

### 2026-12-16 - ADR-043: Composable GA4GH services (core, one crate per standard, gateway)

- **Status:** Accepted 2026-12-17 (after G7 shipped in v0.5.0). Phase 1 (DRS with BRA as first consumer) shipped in v0.5.1. Phase 2 (`edge` as a profile) shipped in v0.5.2. Phase 3 started 2026-12-18 with the `compute` profile (amendment below) and is complete with the acceptance below (released in v0.5.4). Feature work resumes.
- **Context:** Ferrum implements every GA4GH API in one repository, but it can only be shipped whole or as the fixed `edge` bundle. DRS, Beacon, htsget, federation and reference data are always built in; `wes`, `tes`, `trs`, `passports`, `cohorts`, `workspaces` are Cargo features. `ferrum-drs` depends on `ferrum-beacon`, `ferrum-ont` and `ferrum-meta-connect`, and `ferrum-core` holds unrelated features (Outbreak Mode, residency audit, GISAID, field sync, workspaces, Solum consent, power and disk monitoring) next to the shared base. So nobody can take "only DRS" or "DRS and htsget". The original aim of Ferrum Lab Kit (a lab takes only the parts it needs) never got a technical base. BRA has its own Python DRS, so Synaptic Four ships two DRS implementations. Single-standard Rust implementations are rare and useful on their own, possibly more than the whole platform.
- **Decision:**
  1. **Three layers.**
     - **Core** (`ferrum-core`, slimmed): configuration, auth (claims, Passport and visa checks), database pool, SQL dialect and migration runner, error format, GA4GH service-info, `api_paths` (ADR-042), time, SSRF guards, health, OpenAPI helpers, and the **hook traits** extensions plug into (below). Nothing standard-specific, no features.
     - **One crate per standard, pure:** `ferrum-drs`, `ferrum-beacon`, `ferrum-htsget`, `ferrum-wes`, `ferrum-tes`, `ferrum-trs`, plus the Crypt4GH format crate. Each depends only on core (and storage). It serves exactly what its specification defines under `/ga4gh/<product>/<version>` and exposes a library API (its repository, types and services) that extensions build on.
     - **Gateway** (`ferrum-gateway`): composes crates by Cargo features into one binary and mounts spec routers under `/ga4gh/…` and Ferrum routers under `/api/v1/…`. No business logic.
  2. **Where extensions live.** Three kinds, three places:
     - *How a spec endpoint does its job* (storage backend, Crypt4GH at rest with plaintext delivery, checksums at creation, streaming) belongs to the standard crate. It is implementation, not API: the spec path behaves as the spec says.
     - *Ferrum API of one standard* (`/api/v1/drs`: ingest, catalog, stream, view, provenance, object writes; `/api/v1/wes`: cache, cost, logs, provenance; …) goes into a companion crate per standard, `ferrum-<std>-ext`, that uses only the standard crate's public library API. The compiler then guarantees the pure crate does not depend on extensions, and the ext crate proves the library API is sufficient (as it must be for a third party).
     - *Features across standards* (pathogen annotations Beacon×DRS, Outbreak Mode, residency audit, GISAID, field sync, workspaces, Solum consent, ONT/metadata ingest) become their own crates (`ferrum-pathogen`, `ferrum-outbreak`, `ferrum-residency`, …) and plug into standard crates through core hook traits, for example `AccessPolicy` (may this requester read this object or dataset), `ObjectEvents` (object created, read, deleted), `AuditSink` and `DatasetVisibility`. A standard crate calls the hooks it is given; with none registered it behaves as the specification alone.
  3. **Migrations per crate.** Each crate owns its SQL (Postgres and SQLite) and its own migrator; versions stay date-prefixed and unique across crates; the gateway runs the migrators of the crates it was built with. Existing databases keep working (same tables, same version numbers, moved files).
  4. **Profiles instead of every combination.** Named Cargo feature sets: `drs` (DRS, DRS ext, Crypt4GH, auth, SQLite or Postgres), `edge` (DRS, Beacon, htsget, pathogen, outbreak, residency on SQLite; today's edge mode), `full` (everything). Released images and binaries exist only for these profiles. Any other set builds from source with `--no-default-features --features …` and is documented but not released. Ferrum Lab Kit asks what a lab needs and picks a profile (or prints the build command).
  5. **Proof per profile in CI.** For each released profile: (a) `cargo tree` shows no crate outside the profile; (b) a route test shows only the profile's endpoints answer, everything else is 404; (c) HelixTest for exactly the profile's standards; (d) the streaming memory test for profiles with DRS. A profile is released only with all four green.
  6. **Binaries first, libraries later.** Crates are not published on crates.io until their library API has held through one full phase; until then they are versioned with Ferrum and used through the workspace.
  7. **Order.** Phase 0: this ADR. Phase 1: DRS slice (`ferrum-drs` pure, `ferrum-drs-ext`, hook traits in core, `drs` profile) with BRA standalone shipping the `drs` profile instead of its Python DRS and BRA with Ferrum pointing at Ferrum. Phase 2: `edge` rebuilt as a profile from the new crates (same behaviour, same image name). Phase 3: WES, TES, TRS, Beacon, htsget and the remaining core modules. Feature work resumes after phase 3. BRA standalone then takes WES (and TES, if it needs task execution) from a Ferrum profile too, so BRA keeps only its own research features and no GA4GH implementation of its own.
- **Consequences:** One DRS implementation for Ferrum, BRA, edge and federated nodes; smaller images and attack surface per profile; conformance claims per profile that CI proves. Costs: the `ferrum-core` split is the main work and slows features meanwhile; every released profile adds a CI lane; hook traits are a new internal API that must stay small. BRA standalone gains Crypt4GH at rest, streaming and checksums at creation from Ferrum. The API that clients see does not change (ADR-042 paths), so consumers are not affected by the split itself.
- **Acceptance for phase 1:** `cargo build -p ferrum-gateway --no-default-features --features profile-drs` succeeds; its `cargo tree` has no `ferrum-beacon`, `ferrum-htsget`, `ferrum-wes`, `ferrum-tes`, `ferrum-trs`; only `/ga4gh/drs/v1/*` and `/api/v1/drs/*` (plus health and service-info) answer; HelixTest DRS passes; the 256 MiB upload/download memory test passes; BRA standalone runs its DRS tests against the `drs` binary.
- **Acceptance for phase 2:** `--features profile-edge` (alias `edge`, same `-edge` image) passes the same four proofs in CI (`deploy/scripts/ci-profile.sh edge`, job `profile-edge`): its `cargo tree` has no `ferrum-wes`, `ferrum-tes`, `ferrum-trs`, `ferrum-passports`, `ferrum-cohorts`, `ferrum-workspaces`, `ferrum-discovery`; DRS, Beacon, htsget, residency audit and reference data answer and the `full` services answer 404; HelixTest `--profile edge` passes on objects uploaded through the public ingest route (the VCF reaches Beacon through the DRS x Beacon hook); the 256 MiB upload/download memory test passes. The storage root comes from the configuration only, so services cannot fall back to built-in paths.
- **Amendment 2026-12-18 (phase 3, `compute`):** a fourth released profile, `compute`: DRS (as in `drs`) plus WES 1.1, TES 1.1 and TRS 2.0 on Postgres, with no Beacon, htsget, federation, reference data, Passports, cohorts, workspaces, discovery or `/admin`. It is the runtime of BRA standalone, which then implements no GA4GH service itself: BRA's Python WES goes, and its BLAST and PhenoFlow features submit WES runs to Ferrum (BLAST as a small workflow). The `-compute` image is the only one not on distroless: WES runs workflows in the container (`FERRUM_WES_EXECUTOR=local`, Nextflow on PATH, JRE), because BRA standalone has no Docker access; TES with a container backend stays available where the operator enables it. Postgres only for now (WES, TES and TRS have no SQLite support); BRA already runs Postgres. WES no longer depends on reference data: the population/reference check on `POST /runs` is a run-submission hook in `ferrum-core` (`RunSubmitHooks`) that the gateway registers where reference data is built in. WES, TES, TRS, Passports, cohorts and workspaces are switched on by their own gateway features, not by `full`; `/admin` and publish stay `full`. Order of the rest of phase 3: this profile and BRA first, then Beacon/htsget decoupling and the `ferrum-core` split.
- **Acceptance for `compute`:** `--features profile-compute` passes in CI (`deploy/scripts/ci-profile.sh compute`, job `profile-compute`, Postgres service): its `cargo tree` has no `ferrum-beacon`, `ferrum-federation`, `ferrum-reference`, `ferrum-drs-beacon`, `ferrum-htsget`, `ferrum-passports`, `ferrum-cohorts`, `ferrum-workspaces`, `ferrum-discovery`; DRS, WES, TES and TRS answer and the other services answer 404; HelixTest DRS, WES, TES and TRS pass (NON-PILOT: TES noop with HelixTest stubs, as in conformance.yml); the 256 MiB memory test passes; WES runs a Nextflow workflow itself with `workflow_params` and a `workflow_attachment`, and the output carries both.
- **Amendment 2026-12-18 (phase 3, pure standard crates):** Beacon and htsget now depend only on core (and storage, Crypt4GH), like DRS, WES, TES and TRS. Core hooks added: `ReferenceLookup` and `BeaconFederation` (Beacon), `ObjectCatalog` (htsget reads objects through it; `ferrum-drs` implements it). CI proves point 1 for all six standard crates (`deploy/scripts/ci-pure-crates.sh`). Field sync (`ferrum-sync`) and Edge operator accounts (`ferrum-edge-accounts`) left `ferrum-core`, then residency and denied-access audit (`ferrum-audit`), power (`ferrum-power`) and Outbreak Mode with GISAID (`ferrum-outbreak`) behind the core hooks `AuditSink`, `DeniedAccessSink`, `BackgroundWork` and `EmergencyAccess`, the provenance store (`ferrum-provenance`, hook `Provenance`; the graph types stay in core), workspace roles, ADS and Solum consent (`ferrum-access`, with WES's rules behind the hook `RunAccessPolicy`), and field operations (`ferrum-ops`, hook `PlaintextOpener`). Shared vocabulary stays in core on purpose: organism names and NCBITaxon CURIEs, genomic file kinds (htsget classification) and the provenance graph types are used by several standards and carry no behaviour of their own; DRS's htsget-readiness flag stays in DRS for the same reason. Remaining in phase 3: the modules the standard crates still call directly (residency audit and Outbreak Mode in Beacon and DRS; provenance, denied-access audit, power gate and pipeline classification in DRS; provenance, workspaces, Solum consent and ADS in WES) each get a core hook first, then move out; then migrators per crate (point 3).
- **Amendment 2026-12-18 (phase 3, migrations, point 3):** point 3 said existing migrations move to their crates. They do not: they are shared across crates (the first migration creates DRS, WES, TES and TRS tables; later ones alter DRS and WES tables together, add RLS across tables, annotate DRS objects for Beacon), and SQLite has one schema file for all tables. Moving them means editing files, which changes the checksums existing databases recorded, and a fresh install would depend on cross-crate ordering. Instead the migrations up to v0.5.3 are a frozen baseline (Postgres in `ferrum-core/migrations`, SQLite in `ferrum-embed/migrations`), and every migration after it lives in the crate that owns the tables (`<crate>/migrations/{postgres,sqlite}`). The gateway runs the baseline, then the sets of the crates it was built with; all migrators share `_sqlx_migrations` with `ignore_missing` (`ferrum_core::migrate`). A database migrated with crate migrations cannot be opened by v0.5.3 or older.
- **Acceptance for phase 3:** (1) the six standard crates (DRS, Beacon, htsget, WES, TES, TRS) depend on no Ferrum crate but core, storage and Crypt4GH, and `ferrum-core` has only the modules point 1 lists plus shared vocabulary (organisms, genomic file kinds, provenance graph types), both checked by `deploy/scripts/ci-pure-crates.sh`; every feature across standards is its own crate behind a core hook; (2) `drs`, `edge` and `compute` pass their four profile proofs in CI; (3) migrations: the baseline is unchanged (checksum), crate migrations are after it, unique and in both dialects (`deploy/scripts/ci-migrations.sh`), and a database migrated by v0.5.3 starts unchanged under the new runner while a crate migration still runs (`crates/ferrum-gateway/tests/migrations_upgrade.rs`, SQLite in CI, Postgres with `FERRUM_TEST_PG_URL`); (4) no route or published OpenAPI changes (`make openapi-check`); (5) BRA standalone implements no GA4GH service itself (v0.2.19 runs Ferrum `compute`).
- **Alternatives considered:** Pure crates with all Ferrum extensions in the gateway (rejected: the ext code needs storage and repository internals, so the gateway would either duplicate them or the crates would expose everything anyway); everything for a standard in one crate behind a feature flag (rejected: purity would rest on discipline, not on the compiler); runtime plugins (rejected: dynamic loading in Rust is fragile and gains nothing over compile-time profiles); separate repositories per standard (rejected for now: shared core and CI are easier in one workspace; can follow once library APIs are stable).

---

### 2026-12-15 - ADR-042: GA4GH paths carry only the specification

- **Status:** Accepted.
- **Context:** Ferrum is sold and evaluated as a GA4GH implementation, but several Ferrum-only features sit under `/ga4gh/…` and look like part of a standard: DRS `ingest/*`, `stream`, `view`, `contents`, `provenance` and object create/update/delete (`POST /objects` also collides with DRS bulk retrieval); `/ga4gh/crypt4gh/v1` (Crypt4GH is a GA4GH file format, not an API); WES `cache`, `cost`, `metrics`, `logs`, `resume`, `export`, `provenance` and `runs/stale/reconcile`; TES `demo/echo-output`; TRS `internal/register`; Beacon `/query` and the free request parameters `organism`, `amrGene`, `serotype` plus `meta.referenceGenome`. HelixTest `--mode ferrum-africa` checks Ferrum-only `/api/v1/*` endpoints, so a conformance tool also tests vendor features. Readers cannot tell what is GA4GH and what Ferrum added.
- **Decision:**
  1. Under `/ga4gh/<product>/<version>/…` Ferrum serves only what the released specification defines. Extensions there use only the extension points the specification provides: Beacon v2 filters listed at `/filtering_terms`: ontology CURIEs (`NCBITaxon:…` for organisms) and alphanumeric filters (`organism`, `amrGene`, `serotype`, `qScore`; ARO CURIEs for resistance genes once a mapping exists), and the `info` object of Beacon responses; `service-info` fields the service-info spec allows.
  2. Every Ferrum-only endpoint lives under `/api/v1/…`, grouped by product (`/api/v1/drs/…`, `/api/v1/wes/…`, `/api/v1/crypt4gh/…`, …) or by feature (`/api/v1/ingest`, `/api/v1/outbreak`, …).
  3. Moves happen over two consecutive releases. Release N adds the `/api/v1` paths and keeps each old path as an alias that answers with `Deprecation` (RFC 9745 date, `@<epoch>`), `Sunset` (RFC 8594) and `Link: <new path>; rel="successor-version"` headers and logs one warning per path. Release N+1 removes the aliases. The Beacon parameters `organism`, `amrGene`, `serotype` follow the same schedule as aliases of the CURIE filters.
  4. Documentation shows the boundary: one OpenAPI document per GA4GH product that matches the published spec, one separate OpenAPI document for the Ferrum API, and a "Spec / Ferrum extension" marker per endpoint in `docs/GA4GH.md`.
  5. HelixTest and Helix check GA4GH specifications only. Checks of Ferrum-only endpoints move to `tools/ferrum-checks` in this repository. HelixTest keeps checks that call GA4GH endpoints under a deployment condition (for example offline edge mode), because they still test the specification.
- **Consequences:** Spec conformance can be read off the path. Clients of the moved endpoints (Ferrum UI, CLI, Lab Kit scripts, s4-showcase, HelixTest `ferrum-africa`) must switch within one release. DRS writes stay Ferrum-only until a released DRS version defines them (DRS 1.6 upload support is a draft); Ferrum then implements the spec paths and retires its own. Pathogen queries use the same CURIEs that F10 stores as NCBI Taxonomy IDs.
- **Alternatives considered:** Keep the paths and only mark extensions in documentation (rejected: the path is what clients and evaluators see); one vendor prefix inside each product path such as `/ga4gh/drs/v1/x-ferrum/…` (rejected: still under the GA4GH namespace); a separate repository for Ferrum checks (rejected: the checks version with the API they test).

---

### 2026-12-09 - ADR-041: Crypt4GH at rest by default, fail closed without a node key

- **Status:** Accepted, 2026-12-09
- **Context:** Crypt4GH encryption at rest is a core promise of Ferrum, but `[ingest].default_encrypt_upload` was `false`, so a default install stored uploads as plaintext. Edge nodes (Pi, laptop, phone) can be lost or stolen and sync through hubs; a storage, backup or S3 operator should not be able to read the data. A default that encrypts must not lose data: a key that disappears while the objects remain makes them unreadable.
- **Decision:** `default_encrypt_upload = true`. The node key directory defaults to `<local objects root>/.crypt4gh-keys`, so key and objects share one disk, volume or PVC; S3-compatible storage has no default and needs an explicit directory or (Helm) a Secret. On first start the gateway creates the key pair (0600, atomic, verified) when neither file exists **and** no stored object is encrypted to that key (`[encryption].generate_node_key`, default true). Otherwise it does not start: missing key with encrypted objects, half a pair, or no key directory. Opting out is explicit and logged. DRS `size` of an encrypted upload is the plaintext size, matching the checksums and what `/stream` returns.
- **Consequences:** Operators must back up the secret key; the gateway says so when it creates one. The Helm chart refuses to render S3 storage without `config.encryption.keySecret` or `keyDir`. `ferrum-init` writes the key 0600 and hands it to the gateway user (`CRYPT4GH_KEY_OWNER`, default 65532). Encryption costs CPU on ingest and `/stream` (docs/PERFORMANCE-CRYPT4GH.md). Device theft with the key on the same disk is not covered; a passphrase or hardware key store is follow-up work.

---

### 2026-12-09 - ADR-040: Replace chrono with time, behind `ferrum_core::timefmt`

- **Status:** Accepted, 2026-12-09 (proposed and accepted the same day); implemented 2026-12-09 (#142). chrono remains only through htsget-config.
- **Context:** chrono is unmaintained (RUSTSEC-2026-0543, informational). It is a direct dependency of 12 crates and the sqlx timestamp type. Timestamps leave Ferrum as text in four formats, and the residency audit chain hashes one of them, so the replacement must keep every string byte for byte. `time` and `jiff` both trim trailing zeros in fractions (`.12`) where chrono writes `.120`.
- **Decision:** All timestamp formatting and RFC 3339 parsing go through `ferrum_core::timefmt` (`WireTime`, `parse_rfc3339`), pinned by golden tests and a residency hash pin. The replacement is `time`: sqlx 0.9 supports it directly, while `jiff` needs `jiff-sqlx` wrapper types in every row struct. The switch runs crate by crate (docs/TIME-MIGRATION.md).
- **Consequences:** No wire change. `timefmt` keeps a small formatter for chrono-compatible fractions. The `deny.toml` exception for RUSTSEC-2026-0543 is removed in the last step. If sqlx gains a built-in `jiff` feature before step 4, this ADR should be revisited.

---

### 2026-12-08 - ADR-039: Android and iOS phones and tablets as experimental edge targets

- **Status:** Accepted (experimental targets; ADR-026 unchanged), 2026-12-08
- **Context:** A phone has a battery, a mobile modem, GPS, a camera and a hardware key store, and is far more common in field teams than a Pi 5. The edge gateway is one Rust process with SQLite and local files, so it can be built for Android. MinKNOW does not run on Android and Dorado has no phone backend, so a phone cannot replace the sequencing host. ADR-026 names one supported field board and should stay that way until a phone has a recorded field run.
- **Decision:** Build the edge gateway for `aarch64-linux-android` and `x86_64-linux-android` in CI (`android-edge.yml`, NDK API 24) and smoke-test the x86_64 build on Android 10 and 14 emulator images. Treat `target_os = "android"` like Linux for `/proc` memory and power defaults. Add `[power] status_file` (battery JSON written by another process, e.g. `termux-battery-status` or a future app) and `[power] thermal_low_power_celsius`. The phone is the node after sequencing: storage, DRS, Beacon, Crypt4GH, sync over the mobile network. ADR-026 is unchanged: the phone is **experimental**, not a field target.
- **Consequences:** Two manual workflows (`android-edge.yml`, `ios-edge.yml`, `workflow_dispatch` like the rest of product CI, docs/CI.md). MinKNOW does not run on ARM hosts, so the phone serves the steps around sequencing (sample capture, results, sharing), not the sequencer. Public text may say "built for Android and smoke-tested on the Android emulator" only; "runs on phones" needs a recorded physical-device run (`scripts/android/termux-edge-smoke.sh`). Follow-ups in docs/FIELD-MOBILE.md: app shell with foreground service, Keystore, Android ingest paths, metered sync. **Amendment (same day):** iOS joins as experimental: `ios-edge.yml` builds for `aarch64-apple-ios` and the simulator and runs the smoke in the iOS Simulator. iOS needs in-process embedding, so the crate `ferrum-mobile` (C ABI) exists and start-up lives in `ferrum_gateway::server`. `ferrum-storage` gets an `s3` feature; `full` and `edge` keep it, `ferrum-mobile` leaves it out (local files only). Tablets are the same builds. **Not decided:** an iOS or Android app shell and its distribution; whether a phone or tablet becomes a supported target; any MinION control from a phone (depends on Oxford Nanopore).

---

### 2026-10-12 - ADR-029: Published `full-infra` gateway variant

- **Status:** Accepted
- **Context:** Showcase and institute co-deploys need WES/TES/TRS/`/admin` **and** ga4gh-infra Passport validation. GHCR only published `full` (no `external-auth`) and `edge-infra` (external-auth, no WES/TES/admin). ferrum-ui requires `GET /admin/config`.
- **Decision:** Publish **`full-infra`**: default `full` cargo features plus `--features external-auth,tes-docker` (from v0.3.7). Tags `:<sha>-full-infra`, `:full-infra`, `:<tag>-full-infra`. Tag builds include it in the matrix; `workflow_dispatch` defaults omit it so operators can pass `["full-infra"]` alone.
- **Consequences:** One more gateway build per tag. Lab Kit maps broker+WES profiles to `full-infra`. Public demos that enable `FERRUM_TES_BACKEND=docker` must also set `FERRUM_TES_ALLOWED_IMAGES` (digest pins) when Passports are shared.

---

### 2026-10-12 - ADR-030: Optional Passport required for DRS byte access

- **Status:** Accepted
- **Context:** With `require_auth=true`, mutations need a bearer, but middleware still allows requests with no bearer. `check_object_byte_access` only requires a Passport when `dataset_id` or `workspace_id` is set. Seed objects often have neither, so anonymous `/stream` and `/access/*` succeed. Showcase gates those paths in Caddy today.
- **Decision:** Add `auth.require_passport_for_bytes` (env `FERRUM_AUTH__REQUIRE_PASSPORT_FOR_BYTES`), **default false** (unchanged behaviour). When true, `/stream` and `/access/*` require a valid bearer even for objects without dataset/workspace binding. Catalog and metadata GETs stay anonymous for unbound objects. Controlled objects keep existing dataset/workspace rules.
- **Consequences:** Operators who want anonymous catalog + Passport bytes enable one flag. Default demos and existing pilots are unchanged.

---

### 2026-10-12 - ADR-031: Residency audit list requires authentication

- **Status:** Accepted
- **Context:** `GET /api/v1/audit/residency` could be called without a bearer; non-admin filtering already existed but anonymous callers could probe the API. `/residency/verify` stays metadata-only for chain health.
- **Decision:** `GET /residency` returns **401** without a bearer when `require_auth` is on (default). Admins see all rows; other subjects see only their `requester` rows. Verify remains unauthenticated.
- **Consequences:** Auditors and operators must sign in to list entries. Demo `require_auth=false` is unchanged.

---

### 2026-10-12 - ADR-032: `authorization_denied` residency events

- **Status:** Accepted
- **Context:** Denied and anonymous auth failures did not appear on the residency chain. EHDS-style access logging needs those attempts without storing tokens or raw Authorization headers.
- **Decision:** Append `authorization_denied` events (reason: `missing_bearer` | `invalid_token` | `wrong_audience` | `forbidden`) to the residency hash chain. Subject/audience only when a token parsed far enough. Write rate limit (default 30/min process-wide, configurable). For anonymous requests, store a **minimized** client address in `destination` (`audit.anonymous_client_ip`: `omit` default | `truncated` /24 IPv4 or /32 IPv6 | `full`).
- **Consequences:** Chain grows with attack traffic under the rate limit. No secrets in the log. Operators who need fuller IP for incident response set `truncated` or `full` deliberately. Reason and audience are encoded in the `drs_id` column (`reason=<r>[;aud=<a>]`); the residency table has no dedicated columns. `X-Forwarded-For` / `X-Real-IP` are client-controlled unless a trusted proxy overwrites them.
- **Implementation status (v0.3.5):** Middleware records `invalid_token` / `wrong_audience` (and revoked → `invalid_token`). DRS `reject_anonymous_mutation` and `require_passport_for_bytes` missing-bearer paths, plus gateway `GET /api/v1/audit/residency` without a bearer, record `missing_bearer`. DRS `access.rs` Forbidden outcomes record `forbidden` via the shared `DeniedAuditSink` on `AppState` (same rate limit and IP minimization). No token bytes are stored.

---

### 2026-10-12 - ADR-035: Reference S3 backend is SeaweedFS (MinIO out of Compose)

- **Status:** Accepted
- **Context:** MinIO Hub pulls return 401 and `dl.min.io` returns 410; the v0.3.5 offline-bundle release step failed. s4-showcase exercised Ferrum S3 against Garage and SeaweedFS (16/16). Garage’s own repository licenses the project **AGPL-3.0** (not Apache-2.0). MinIO is also AGPL-3.0.
- **Decision:** Reference Compose, offline bundle, and Helm `values-local` use **SeaweedFS 3.80** (Apache-2.0, digest-pinned). Document Garage and MinIO as **bring-your-own S3** with a tested-backends table. Release workflow treats the offline image bundle as **optional** so a third-party pull failure does not block the GitHub Release.
- **Consequences:** Operators who need Garage (showcase Contabo) or MinIO configure `FERRUM_STORAGE__S3_*` themselves. Shipping AGPL storage daemons remains an operator obligation for those products. Ferrum's Apache-2.0 licence does not cover them.
- **Alternatives considered:** Keep MinIO and build from source (rejected: AGPL + release fragility); make Garage the reference despite AGPL (rejected: same AGPL class as MinIO for the reference pin).

---

### 2026-11-28 - ADR-038: UserInfo Visas are reused for at most 60 seconds

- **Status:** Accepted. Amends ADR-034 (cache TTL).
- **Context:** ADR-034 caches the Visas from UserInfo per token until the token's `exp`. A Visa revoked at the visa-registry (ga4gh-infra 0.2.10 removes it when a DAC revokes the grant) or a Passport revoked at the broker kept working in Ferrum for the rest of the token's lifetime, often an hour or more.
- **Decision:** A fetched Visa bundle is reused for at most `FERRUM_AUTH__USERINFO_CACHE_SECS` seconds (default **60**, `0` turns the cache off, values above 3600 or invalid values fall back to the default with a warning), and never past `exp`. After that, the next request asks UserInfo again; a 401/403 then rejects the token (ADR-037) and a removed Visa is gone. The ADR-036 identity-only result stays cached 300 s, because empty Visas grant nothing.
- **Consequences:** Revocation reaches Ferrum within a minute. UserInfo gets at most one request per active token per minute per gateway process, cheap against the broker's in-memory store. Operators who need instant revocation set `0` and pay one UserInfo call per request.
- **Alternatives considered:** Read the visa-registry `/revoked-jtis` list (rejected for now: needs a second trusted endpoint and its own cache, and does not cover Passport revocation at the broker); keep caching until `exp` (rejected: revocation could take hours).

---

### 2026-11-28 - ADR-037: UserInfo 401 or 403 rejects a Passport with an empty Visa list

- **Status:** Accepted. Amends ADR-036.
- **Context:** ADR-036 treats every UserInfo failure for a present-but-empty `ga4gh_passport_v1` as "no Visas" and keeps identity-only access, because ga4gh-infra up to v0.2.10 answered 401 for a researcher without Visas in `embed_visas = true` mode. The same 401 is what the broker answers for a token it no longer knows (`embed_visas = false` after a restart, eviction or revoke). So after a broker restart Ferrum kept serving data that the identity alone allows, and the showcase check "broker restart Ferrum fail closed" returned 206. ga4gh-infra ADR-007 (v0.2.11) makes 401 mean "token not known" in both modes and answers 200 with an empty list for a user without Visas. OIDC Core also reads a UserInfo 401 as an invalid token.
- **Decision:** For a present-but-empty list, a UserInfo **401 or 403** rejects the token (invalid token, not cached, asked again on the next request). Every other failure (issuer unreachable, timeout, other status, bad JSON) keeps ADR-036: identity only, cached for 300 seconds. An absent claim keeps ADR-034 (fail closed on any error).
- **Consequences:** A broker restart, eviction or revoke now denies until the user signs in again. With ga4gh-infra up to v0.2.10 in `embed_visas = true` mode, a researcher without Visas is refused again whenever the issuer is reachable; pin ga4gh-infra v0.2.11 or later. The co-deploy case where the issuer is unreachable from the gateway stays identity-only. Visas already cached for a token are still used until its `exp` (tracked separately).
- **Alternatives considered:** A config flag for brokers that answer 401 for users without Visas (rejected: non-standard behaviour, and our broker no longer does it); reject on every UserInfo failure (rejected: the unreachable-issuer co-deploy case of ADR-036 would break again).

---

### 2026-11-21 - ADR-036: An embedded empty Visa list grants identity-only access

- **Status:** Accepted. Amends ADR-034 for one case.
- **Context:** ADR-034 treats every Passport with an empty `ga4gh_passport_v1` as "Visas are behind UserInfo" and fails closed when UserInfo fails. A broker with `embed_visas = true` also sends an empty list for a researcher who has no Visas, and ga4gh-infra up to v0.2.9 stores no UserInfo document in that mode, so UserInfo answers 401. Such a researcher was refused with 401 even for data that needs no Visa (workspace membership, public objects). In the ferrum+infra co-deploy the configured issuer (`http://localhost:8180`) is also unreachable from inside the gateway container. The HelixTest check "Passport accepted on Ferrum DRS" failed for this reason from v0.3.7 on.
- **Decision:** Ferrum separates two cases after the access token is validated (external auth only):
  - `ga4gh_passport_v1` **absent**: Visas are not embedded. ADR-034 applies unchanged: UserInfo from discovery of the configured issuer, fail closed on any error.
  - `ga4gh_passport_v1` **present and empty**: Ferrum still asks UserInfo, because brokers up to ga4gh-infra v0.2.9 send `[]` in both modes. If UserInfo returns Visas, they are used. If UserInfo fails (unreachable, non-2xx, bad JSON), the Passport carries no Visas: the request continues with the identity only (subject, groups), and no Visa-based access. The empty result is cached for 300 seconds (never past token `exp`) before UserInfo is asked again. An expired token is still refused.
  - With no Visa JWTs, the clearinghouse `extract_visas` call is skipped (it would ask UserInfo a second time).
- **Consequences:** A Passport without Visas works for everything the identity alone allows. Empty Visas cannot grant access, so no Visa-gated object becomes reachable. Trade-off: with an older broker in `embed_visas = false` mode, a broker restart (UserInfo 401) now degrades to identity-only access instead of 401 until the user signs in again; access that needs Visas is refused either way. A broker that omits `ga4gh_passport_v1` when it does not embed gets the strict ADR-034 behaviour. Each failed UserInfo attempt logs a warning.
- **Alternatives considered:** Keep ADR-034 for both cases (rejected: refuses valid users without Visas); skip UserInfo whenever the list is present (rejected: older brokers in `embed_visas = false` mode would lose all Visas); a config flag per deployment (rejected: one more setting for a case the claim already tells apart).

---

### 2026-10-12 - ADR-034: UserInfo Visa fetch for empty `ga4gh_passport_v1` (external auth)

- **Status:** Accepted. Amended by ADR-036 for a Passport whose `ga4gh_passport_v1` is present and empty.
- **Context:** ga4gh-infra ADR-005 lets brokers mint Passport-scoped access tokens with an empty `ga4gh_passport_v1` and deliver Visas from `GET /userinfo`. Ferrum external-auth resource servers only read embedded Visas, so `embed_visas = false` denied every controlled access. Taking a UserInfo URL from token claims would be SSRF.
- **Decision:** When `auth.mode` is `external` and a validated access token has an empty `ga4gh_passport_v1`, Ferrum GETs `userinfo_endpoint` from **OIDC discovery of the configured issuer only** (same document rules as ADR-028: issuer match, scheme match). Forward the same Bearer. Cache Visa JWT strings keyed by **SHA-256 of the raw token**, TTL bounded by token `exp` and a process max entry count (1024). Any discovery/HTTP/JSON/scheme error, timeout, or non-2xx (including broker restart → UserInfo 401) **fails closed** (treat as invalid token). Default `embed_visas = true` on the broker is unchanged; this path is idle when Visas are embedded. Builtin auth does not fetch UserInfo.
- **Consequences:** Operators can lower edge header limits with ga4gh-infra `embed_visas = false` once Ferrum is on this release. Cache memory is bounded; after broker restart, cached entries expire with the token and a fresh UserInfo 401 denies access until re-login. No UserInfo URL is taken from JWT claims.
- **Alternatives considered:** Always require embedded Visas (rejected: fights ADR-005); follow `userinfo` from token claims (rejected: SSRF); unbounded cache (rejected); treat empty Visas as anonymous success (rejected: fail closed).

---

### 2026-10-12 - ADR-033: Label HelixTest WES/TES stubs as simulated

- **Status:** Accepted
- **Context:** HelixTest stubs (`FERRUM_WES_HELIXTEST_STUBS`, `FERRUM_TES_HELIXTEST_STUB`) invent run states / echo output. Public demos must not imply real compute.
- **Decision:** When those env flags are set, WES and TES `service-info` (and WES tags) include an explicit **simulated** / NON-PILOT marker. Real executors are unchanged and remain the default (stubs off).
- **Consequences:** Copy and UI can key off service-info. No change to production executor paths.

---

### 2026-10-03 - ADR-028: Discover broker JWKS from the issuer

- **Status:** Accepted
- **Context:** External auth required `jwks_url` or `jwks_file` even when `issuer` was set. Operators then named the broker JWKS by hand. Guessing `/.well-known` from a URL path, or accepting a JWKS URI on a different scheme, would trust a key the issuer document did not pin.
- **Decision:** When `auth.mode` is `external`, `issuer` is set, and both `jwks_url` and `jwks_file` are unset, Ferrum GETs `{issuer}/.well-known/openid-configuration`. The document `issuer` must equal the configured issuer after trimming a trailing slash. `jwks_uri` must be present and use the same scheme as the issuer. That URI is fetched and cached for `jwks_cache_ttl_secs` (default 3600). A failed fetch, a missing `jwks_uri`, or an issuer mismatch fails closed. An explicit `jwks_url` or `jwks_file` skips discovery. `require_auth` stays default true. The discovery URL is not inferred from a path segment other than the standard OIDC suffix on the configured issuer.
- **Consequences:** A co-deploy can start with `FERRUM_AUTH__ISSUER` and no JWKS URL. The JWKS URL remains the override. Builtin mode does not perform this fetch.
- **Alternatives considered:** Always append `/jwks.json` (rejected: that guesses); follow a `jwks_uri` on another scheme (rejected: that upgrades or downgrades trust); fall back to a cached document after a failed refresh (rejected: fail closed).

---

### 2026-10-03 - ADR-027: DRS mutations require a bearer token

- **Status:** Accepted
- **Context:** `POST /ga4gh/drs/v1/objects` checked the caller only when the body set `workspace_id`. `PUT` and `DELETE` on an object, and `POST /ingest/url`, `/ingest/batch`, and `/ingest/file`, had the same gap. With `FERRUM_AUTH__REQUIRE_AUTH=true`, a request without a bearer token could create a DRS object. `GET /api/v1/audit/residency/verify` stays unauthenticated. It returns chain metadata and no audit entries. Tightening that route is not this decision.
- **Decision:** When `require_auth` is enabled, object create, update, and delete refuse a missing bearer token before they read `workspace_id`. The status is 401. A present token still has to pass the existing workspace editor check when `workspace_id` is set. `require_auth` false is unchanged and remains the explicit non-pilot setting. The default stays fail-closed.
- **Consequences:** Callers that posted objects with no token, including a demo seed, must send `Authorization: Bearer`. Anonymous reads are not changed by this ADR. `/api/v1/audit/residency/verify` still has no auth check.

---

### 2026-09-29 - ADR-026: One supported field edge board

- **Status:** Accepted
- **Context:** Docs named Pi 4 and Pi 5, 4 GB and 8 GB, microSD and USB SSD, and 32-bit ARM, as if they were the same field target. The gnu ARM64 flags are Cortex-A76. CI compiles ARM64 and does not boot a Pi. The field claim has to be one board a reader can buy.
- **Decision:** The supported field edge board is a **Raspberry Pi 5 with 8 GB RAM** (16 GB is the same board with more RAM), **64-bit** Raspberry Pi OS or Ubuntu 24.04 ARM64, and **USB SSD or NVMe** for the Ferrum data directory. Pi 4, Pi 5 1 GB/2 GB/4 GB, and 32-bit OS are not field targets. Ferrum’s share of that 8 GB board stays `max_memory_mb = 3072` (container limit 3 GB) so the OS, Docker, optional Solum Track A, and ga4gh-infra fit on the same machine. Edge-mode binaries on x86_64 and macOS remain developer and lab paths. They are not a second field board.
- **Consequences:** Lab Kit `install-on-pi.sh` and the Demo `install-ferrum-edge.sh` refuse a board that is not a Pi 5, not 64-bit, under about 7 GB `MemTotal`, or whose data directory sits on `mmcblk`. No installer profile is generated for MinION Mk1C, Illumina instruments, or institute rack servers. Those machines produce files or run the hub. Ferrum ingests the files. Sequencing and basecalling stay on the Oxford Nanopore or Illumina host.
- **Not decided:** Raising the 3072 MB Ferrum cap after a measured combined run on this board. Crypt4GH throughput on this board remains a target until someone records `cargo bench` there.

---

### 2026-08-15 - Named gateway image variants (full / edge / edge-infra)

- **Context:** Lab Kit selects GA4GH surfaces with runtime `FERRUM_SERVICES__ENABLE_*` on the full monolith image. Field/Pi operators still pull WES/TES/TRS code. Arbitrary per-lab compile matrices in Lab Kit would duplicate Ferrum CI (SBOM, signing, features).
- **Decision:** Ferrum publishes **three** GHCR variants from `deploy/Dockerfile`: **full** (unsuffixed `:<sha>`), **edge** (`--features edge`), **edge-infra** (`edge,external-auth`). Lab Kit maps profiles onto those tags and may wrap `scripts/build-variant-image.sh` for a local/custom architecture. No combinatorial image factory.
- **Consequences:** Beacon+DRS stacks use a smaller binary; htsget remains compiled into `edge` (disable at runtime). Custom cargo feature lists are an escape hatch (`FERRUM_GATEWAY_FEATURES`), not a product surface. GHCR default remains linux/amd64; arm64 is `docker build --platform` / Lab Kit `build image`.

---

### 2026-08-10 - ADR-025: Optional Metadata Store API in Ferrum

- **Status:** Accepted (M0/M1 shipped; M2+ phased)
- **Context:** ferrum-meta is the schema plane; Ferrum already persists submissions in `metadata_submissions` at ingest and binds DRS via `metadata_ref`. Users still could not manage (PUT/GET/list) scientific metadata over HTTP as first-class infra. A full catalog/export service was out of scope for the first shippable claim.
- **Decision:**
  - Keep **ferrum-meta** schema-only.
  - Add optional Ferrum **`[metadata_store]`** (`FERRUM_METADATA_STORE__ENABLED`) mounting **`/api/v1/metadata/*`** over the existing `metadata_submissions` table (document-first).
  - Default **off**; ingest-time storage remains available either way.
  - Auth mirrors ingest: writes need `can_ingest` when `require_auth`; reads need `can_analyze`.
  - **M2:** version history (`metadata_submission_versions`), `If-Match` / `expected_version`, DRS attach/detach.
  - Later phases (JSONB query, Beacon binding, archive export) follow [IMPLEMENTATION-PLAN-METADATA-STORE.md](docs/METADATA-STORE-ROADMAP.md).
- **Consequences:** Hub/Lab-Kit can opt in without Edge paying a default surface. No separate microservice. Not an EGA/GHGA acceptance claim. Clinical SoR stays in Solum.
- **Alternatives considered:** Separate metadata microservice (ops tax); normalize LinkML entities day-1 (schema drift); put scientific description in ADS (wrong plane).

---

### 2026-06-18 - ADR-018: Rename Laptop Mode to Edge mode

- **Status:** Accepted
- **Context:** “Laptop Mode” implied shared lab laptops were the primary target, but those machines typically run the full Docker stack (`make up`). The single-binary embedded deployment targets Raspberry Pi 5, ARM SBCs, and other **edge** nodes at the periphery of a federated genomics network — often offline or intermittently connected.
- **Decision:** Rename user-facing and build terminology to **Edge mode**. Cargo feature `edge` replaces `laptop` (`laptop` remains a deprecated alias for one release cycle). Build profile `release-edge` replaces `release-laptop`. Scripts: `build-edge-native.sh`, `ci-edge-demo-e2e.sh`, Makefile target `make edge`. CLI accepts `--edge` alongside existing `--offline`. Config section `[africa]` unchanged (geographic profile); deployment mode label `edge` in UI/API.
- **Consequences:** Documentation, CI job names, and website copy updated. Prebuilt release artifacts unchanged (same binary contents). Operators using old script names see deprecation warnings. HelixTest and Lab Kit `field-edge` profile naming now align with Ferrum Edge mode.
- **Alternatives considered:** “Embedded mode” (rejected: too implementation-focused); “Field mode” (rejected: overlaps with marketing URL `ferrum-field` but less precise for federation topology).

---

### 2026-06-18 - ADR-019: Field sync queue (design)

- **Status:** Accepted (design); implementation phased per [FIELD-ECOSYSTEM.md](docs/FIELD-ECOSYSTEM.md)
- **Context:** Edge nodes accumulate DRS objects and metadata offline. When connectivity returns, operators need a reliable, resumable, auditable upload path to a hub (cloud S3, national node, or peer Ferrum instance) without re-ingesting from MinION.
- **Decision:** Introduce a **sync queue** as an append-only SQLite table (`sync_queue`) on edge nodes, managed by `ferrum sync` CLI subcommands:
  - `ferrum sync status` — list pending/completed/failed items with byte counts
  - `ferrum sync enqueue [--object-id …] [--all-local]` — mark DRS objects for upstream sync
  - `ferrum sync push --target <url>` — upload pending items (DRS PUT/multipart or hub-specific adapter)
  - `ferrum sync pull` — optional: fetch hub metadata updates (future)
  Each queue entry stores: `object_id`, `target_url`, `state` (pending|in_progress|completed|failed), `bytes_total`, `bytes_sent`, `resume_token`, `crypt4gh` flag, `metadata_bundle_ref` (ferrum-meta submission id), `created_at`, `last_attempt_at`, `error_message`. Upload uses existing `BandwidthMonitor` and `transfer_checkpoints` where applicable. All successful pushes append to `residency_audit`. Crypt4GH objects stream encrypted; plaintext objects may be re-wrapped on push when `[sync] encrypt_on_push = true`.
- **Consequences:** Phase 1 implements schema + CLI skeleton + design doc; full push adapters in Phase 4 of maturity plan. Conflicts (same sample id at hub) resolved by hub policy (reject or version suffix) — documented, not auto-merged. No background daemon required; operator runs `sync push` when link is up (suitable for intermittent VSAT/USB tether).
- **Alternatives considered:** Always-on background sync (rejected: bandwidth and power cost); manual `curl` re-upload (rejected: no resume, no audit); rsync of object directory (rejected: bypasses DRS metadata and consent bindings).

---

### 2026-06-19 - ADR-024: Field ecosystem alignment (Phase 7)

- **Status:** Accepted
- **Context:** Ferrum Edge mode is deployed via Ferrum-Lab-Kit, compared in Ferrum-GA4GH-Demo docs, and validated by HelixTest Africa profiles. Naming drift (`laptop` vs `field-edge`) and Pi-vs-Demo confusion blocked operators.
- **Decision:** Document canonical **`field-edge` / Edge mode** mapping in FIELD-ECOSYSTEM; Pi path uses `install-field-edge.sh` (not Demo Docker on ARM). Supplement HelixTest Africa with Ferrum Rust tests for WES reference mismatch, bandwidth, and power (503). Website copy deck + CLI field i18n (en/fr/de). **Defer** laptop alias removal to v0.3 major; inventory in FIELD-ECOSYSTEM.md.
- **Consequences:** Post-roadmap follow-ups tracked in [FIELD-ECOSYSTEM.md](docs/FIELD-ECOSYSTEM.md); external Lab Kit repo may need separate PR.

---

### 2026-06-19 - ADR-023: Field backup and integrity strategy (Phase 6)

- **Status:** Accepted
- **Context:** Edge Pi nodes need operator-run disaster recovery without Docker/Postgres tooling. Silent bit-rot on USB SSDs can corrupt genomics objects while SQLite metadata still looks valid.
- **Decision:** **`ferrum backup create|restore`** packages SQLite + local `objects/` into a versioned tar.gz. **`ferrum backup verify`** and optional **`[ops] verify_checksums_on_startup`** compare on-disk bytes to DRS SHA-256 checksums and refuse gateway start on mismatch. Solar power behaviour unchanged (503 in emergency); ops docs cover systemd + journald rotation.
- **Consequences:** Operators must stop the gateway before restore. Hub/Postgres deployments use their own backup tools; this ADR applies to Edge SQLite mode only.

---

### 2026-06-19 - ADR-022: Field variant calling strategy

- **Status:** Accepted
- **Context:** Phase 5 closes the MinION → analysis loop. Edge Pi nodes cannot run full GATK/DeepVariant locally; operators need a clear split between field QC and hub variant calling.
- **Decision:** **Default:** lightweight QC on Edge (`ferrum pipeline qc`, NanoStat → `/api/v1/ingest/ont-metrics`); **variant calling** forwarded to hub WES when online (`ferrum pipeline forward-wes`, federated WES in `ferrum-wes`); **local minimap2/small-caller** reserved for future opt-in profile (not Phase 5). VCF results indexed locally via `vcf_index` (capped) for Beacon queries before sync.
- **Consequences:** Hub must expose WES + sufficient compute; offline field nodes queue VCF/FASTQ via Phase 4 sync. See [FIELD-ONT-BASECALLING.md](docs/FIELD-ONT-BASECALLING.md).

---

### 2026-06-19 - ADR-021: Field sync queue implementation (Phase 4)

- **Status:** Accepted
- **Context:** ADR-019 defined the sync queue design; Phase 3 delivered auth for `ferrum:sync_operator`. Operators need resumable hub upload, consent filtering, sneakernet export, and audit trail when connectivity returns.
- **Decision:** Implement `sync_queue` in embedded SQLite; `ferrum sync` CLI (`status`, `enqueue`, `push`, `export`); hub adapter via `/api/v1/ingest/upload` (+ chunked resume); `[sync]` config for DUO/consent policy; optional `/api/v1/sync/*`; `register_on_push` for ga4gh-infra; 409 conflict documented in [docs/FIELD-SYNC-HUB.md](docs/FIELD-SYNC-HUB.md).
- **Consequences:** Edge CLI skips re-running core migrations on existing Edge DBs (`run_migrations=false`). CI: `ci-field-sync-e2e.sh` covers enqueue/push/export and beacon `federate=true` smoke.

---

### 2026-06-19 - ADR-020: Offline JWKS and Edge operator accounts

- **Status:** Accepted
- **Context:** Field Edge nodes may operate without internet for days. JWKS fetch every 5 minutes fails offline; shared MinION laptops need multiple operators without full ga4gh-infra UI.
- **Decision:** Default JWKS cache TTL **7 days**; support **`jwks_file`** for local JSON (no HTTP). Field roles `ferrum:collector`, `ferrum:analyst`, `ferrum:sync_operator` enforced on ingest when `require_auth=true`. SQLite **`edge_operator_accounts`** + `ferrum auth account add|list|login` for PIN-based local tokens. Update bundles may include pre-provisioned JWKS sets. `/health` reports clock skew via NTP probe.
- **Consequences:** Operators rotate keys via USB/signed bundle without broker uptime. See [docs/FIELD-AUTH-OFFLINE.md](docs/FIELD-AUTH-OFFLINE.md).
- **Alternatives considered:** Permanent demo mode on Edge (rejected: no audit trail for multi-user devices).

---

### 2026-06-12 - ADR-017: External auth plane owned by ga4gh-infra in co-deploy

- **Status:** Accepted
- **Context:** Ferrum embedded `ferrum-passports` (broker + visa issuance) duplicated ga4gh-infra's AAI stack. Co-deploying both caused port clashes (8080), split-brain auth, and divergent Passport validation logic.
- **Decision:** When `[auth] mode = "external"` (or `FERRUM_AUTH__MODE=external`), Ferrum disables built-in `/passports/v1`, validates Passports via `ga4gh-clearinghouse`, and optionally registers GA4GH data services in ga4gh-infra's service-registry (`ferrum-discovery`). Standalone Ferrum keeps `mode = "builtin"` unchanged.
- **Consequences:** Co-deploy requires sibling `ga4gh-infra` for path deps (`ga4gh-clearinghouse`, `ga4gh-types`) or published crates. Docker co-deploy uses `deploy/Dockerfile.gateway-monorepo` with monorepo build context. Ferrum owns data plane (DRS, WES, Beacon, …); ga4gh-infra owns identity plane (broker, visas, DUO, ADS, registry).
- **Alternatives considered:** Permanent dual broker in Ferrum (rejected: duplication); Ferrum as sole auth stack (rejected: violates GA4GH AAI separation of concerns).

---

### 2026-06-12 - ARM64 as first-class build target

- **Context:** Raspberry Pi 5 (Cortex-A76, ARM64) is the primary edge hardware for Africa deployments. Hardware AES/SHA2 and NEON acceleration are critical for Crypt4GH performance in field conditions.
- **Decision:** Add target-specific RUSTFLAGS in `.cargo/config.toml` for `aarch64-unknown-linux-gnu`, `aarch64-apple-darwin`, and `x86_64-unknown-linux-gnu`. Use the existing `crypt4gh` / RustCrypto stack (ChaCha20-Poly1305 + NEON). Add ARM64 workspace cross-build and Crypt4GH benchmark compile jobs to CI.
- **Consequences:** Crypt4GH encryption on Pi 5 targets **>500 MB/s** throughput when NEON is active. Binary size target **<50 MB** for `ferrum-gateway` on microSD. Cross-compilation in CI uses `gcc-aarch64-linux-gnu` (no physical Pi required).
- **Not decided:** SVE (Scalable Vector Extension) — Pi 5 Cortex-A76 supports SVEv1 but not SVE2. Investigate in a future ADR if throughput targets are not met.

---

### 2026-06-11 - ADR-016: Pluggable reference genome registry

- **Status:** Accepted
- **Context:** African deployments need H3Africa/AWI-GEN and pathogen references as first-class options; hard-coding GRCh38 in WES/Beacon couples Ferrum to a single global reference and hides population-specific accuracy trade-offs.
- **Decision:** `reference_genomes` table with seeded metadata (no auto-download); HTTP registry at `/api/v1/references`; WES `REFERENCE_MISMATCH` warnings for African-origin inputs with global references; Beacon `meta.referenceGenome` for pathogen queries.
- **Consequences:** Operators must ingest and associate FASTA files explicitly. Registry entries are portable across SQLite and PostgreSQL. HelixTest Africa mode validates registry and related paths without changing standard Ferrum conformance.
- **Alternatives considered:** Bundled reference FASTA (rejected: gigabyte repo size); silent auto-selection of African reference (rejected: operator must choose explicitly).

---

### 2026-06-11 - ADR-015: Append-only chained residency audit log

- **Status:** Accepted
- **Context:** African operators need tamper-evident proof of where genomic data went (downloads, federation queries, outbreak events) without relying on external SIEM for baseline compliance.
- **Decision:** `residency_audit` table with per-row `prev_hash` / `entry_hash` over canonical JSON; SQL triggers block UPDATE/DELETE; HTTP query + verify endpoints; no delete API.
- **Consequences:** Chain verification is O(n) over entry count; tampering any row invalidates `chain_valid`. Works on SQLite and PostgreSQL.
- **Alternatives considered:** External blockchain (rejected: operational overhead); mutable application logs (rejected: not tamper-evident).

---

### 2026-06-11 - ADR-014: P2P federated Beacon (no central coordinator)

- **Status:** Accepted
- **Context:** Cross-site pathogen surveillance in Africa often lacks a always-on central Beacon aggregator; sites already trust bilateral peering.
- **Decision:** Config-driven peer list per Ferrum node; opt-in `federate=true` on `GET /g_variants`; parallel fan-out with non-fatal peer failures; union/intersection/local_first aggregation; per-peer rate limits.
- **Consequences:** No HelixTest change when `federate` omitted. Operators must configure peer URLs and optional service tokens. Amplification mitigated by `peer_requests_per_minute`.
- **Alternatives considered:** Central federation hub (rejected: single point of failure); always-on background sync (rejected: bandwidth cost).

---

### 2026-06-11 - ADR-013: Outbreak Mode (policy-based emergency sharing)

- **Status:** Accepted
- **Context:** Countries sharing pathogen genomics quickly during outbreaks may face punitive travel or trade responses. Operators need selective, auditable sharing—not binary share-everything or share-nothing.
- **Decision:** Config-driven **policies** (not ad-hoc manual grants) with explicit activation/deactivation, `outbreak_audit` append-only logging, and two access tiers: **`beacon_only`** (emergency yes/no Beacon bypass for listed recipients) vs **`full`** (Beacon bypass plus separate per-object download approval). GISAID packages generated offline via CLI, not an HTTP endpoint.
- **Consequences:** Requires explicit `[outbreak] enabled = true` and Passport visa `ferrum:outbreak_activator`. Human genomics Beacon paths unchanged when pathogen filters absent. Download approval endpoint prevents silent full-data exfiltration even under emergency policies.
- **Alternatives considered:** Permanent open Beacon for pathogen data (rejected: no audit, no revocation); manual DAC exceptions per query (rejected: not scalable in outbreak timelines).

---

### 2026-06-11 - ADR-012: Embedded backends for resource-constrained deployments

- **Status:** Accepted
- **Context:** African genomics labs often run on shared laptops with intermittent connectivity, without PostgreSQL, MinIO, or container registries. Ferrum previously assumed always-on network and external services at startup.
- **Decision:** Add `ferrum-embed` with SQLite + `LocalStorage` backends, `[africa]` config profile, and `FERRUM_OFFLINE=1`. Production PostgreSQL/S3 paths remain unchanged. Backend selection: `EmbedMode::Full` vs `Sqlite` based on config and env.
- **Consequences:** Single-node laptop deployments need no external services; SQLite has write concurrency limits. DRS, Beacon, and local storage run on SQLite in laptop mode; HelixTest conformance continues on PostgreSQL.
- **Alternatives considered:** Bundled PostgreSQL in Docker (rejected: too heavy for 16 GB laptops); mandatory cloud sync (rejected: violates offline-first requirement).

---

### 2026-04-10 - Establish cross-repo quality and security baseline

- **Context:** Repositories had uneven governance and CI security posture.
- **Decision:** Standardize governance docs, quality gates, and security scanning workflows.
- **Consequences:** Better consistency and contributor trust; ongoing maintenance required to keep checks aligned with stack changes.
