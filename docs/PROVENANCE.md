# Data provenance and lineage

Ferrum tracks **provenance** as a directed acyclic graph (DAG) linking DRS objects and WES runs: which runs consumed which objects as inputs, which runs produced which objects as outputs, and which objects were derived from others (e.g. manual ingest with `derived_from`).

This enables **lineage queries** (upstream/downstream), **visualization** in the UI, and **RO-Crate export** for citation and submission to Zenodo/Figshare.

There are two layers, and they answer different questions:

| | Kept by | Answers |
|---|---|---|
| **The graph** (this page, first part) | Ferrum, in its database | Which run used this file? What was made from it? |
| **The signed record** ([below](#a-signed-record-of-every-run-helios)) | HELIOS, one file per run | What exactly ran on what, and has this report been changed since? |

The graph is live and can be queried. An administrator of the database can change it. The record is a file that anyone with the public key can check without Ferrum.

---

## Model

- **Nodes:** DRS objects (`drs_object`), WES runs (`wes_run`) and arrivals (`ingest`: how, when and by whom an object came in).
- **Edges:** `input` (object → run), `output` (run → object), `derived_from` (object → object), `ingested` (arrival → object).

Edges are stored in `provenance_edges`; a recursive view `provenance_lineage` supports traversal with a depth limit and cycle detection.

---

## When provenance is recorded

| Event | Action |
|-------|--------|
| **WES run submitted** | `workflow_params` is scanned for `drs://` URIs; for each resolved object ID, `record_wes_input(run_id, object_id)` is called. |
| **WES run completes** | When outputs are registered in DRS (e.g. auto-ingest), call `record_wes_output(run_id, object_id)` for each output. |
| **An object arrives** (upload, registration, sync, USB, sequencer) | An arrival with its channel is written and linked to the object. Who uploaded it is shown only to that person and to administrators. |
| **DRS ingest with `derived_from`** | POST `/api/v1/drs/ingest/url` or `/ingest/batch`, or **`POST /api/v1/ingest/register`** with `kind: "url"` and `derived_from`, can include `drs://` URIs; for each resolved source object, `record_derived_from(from_id, to_id)` is called. |

Provenance is only written when a **provenance store** is configured (PostgreSQL; optional).

---

## API endpoints

| Where | Method | Path | Description |
|-------|--------|------|-------------|
| DRS | GET | `/api/v1/drs/objects/{object_id}/provenance` | Lineage for a DRS object. Query: `direction=upstream\|downstream\|both`, `depth=1..20`. Returns `{ object_id, direction, graph: { nodes, edges, mermaid } }`. |
| WES | GET | `/api/v1/wes/runs/{run_id}/provenance` | Lineage subgraph for a run (all inputs and outputs). Returns `{ run_id, graph: { nodes, edges, mermaid, cytoscape } }`. |
| WES | GET | `/ga4gh/wes/v1/provenance/graph` | Generic subgraph. Query: `root_id`, `root_type=drs_object\|wes_run`, `direction`, `depth`. Powers the UI graph view. |
| WES | GET | `/api/v1/wes/runs/{run_id}/export/ro-crate` | Download run as RO-Crate (ZIP with `ro-crate-metadata.json`) for citation and submission. |

---

## UI

- **DRS object detail** (`/data/objects/:id`): **Lineage** tab shows upstream/downstream graph (cytoscape.js), with Export PNG and Export Mermaid.
- **WES run detail** (`/workflows/runs/:id`): **Lineage** tab shows inputs and outputs and their connections.
- **Dashboard:** **Recent provenance** lists the last 10 runs with links to their lineage page.

---

## RO-Crate export

`GET /api/v1/wes/runs/{run_id}/export/ro-crate` returns a ZIP containing:

- **ro-crate-metadata.json** — [RO-Crate 1.1](https://w3id.org/ro/crate/1.1): `@graph` with CreativeWork (metadata), Dataset (the run with `hasPart` = inputs/outputs), SoftwareApplication (workflow), CreateAction (the run with `result` = outputs).

Inputs and outputs are taken from provenance edges when available, otherwise from the run’s `outputs` field. The crate can be submitted to Zenodo, Figshare, or similar for DOI and long-term preservation.

---

## Configuration

The graph needs PostgreSQL. A gateway that runs with PostgreSQL keeps it without a setting. On SQLite (edge nodes) there is none, and the paths above answer that it is missing.

---

## A signed record of every run (HELIOS)

[HELIOS](https://github.com/SynapticFour/HELIOS) is a separate program under the same licence. Its command `helios ferrum-watch` runs next to Ferrum, asks for finished runs over the standard WES API and writes one signed report for each, also for failed runs. The workflow is not changed and does not know about it, and nobody has to start a command per run. Use HELIOS 0.4.1 or newer. Older versions do not know the engine and the containers of CWL and Cromwell runs, and with Nextflow they would write the token of a link into the report.

A report names the input files with their checksums, the workflow files with their source, the engine and its version, the containers with their digests, the parameters, the result files with their checksums, the exit code and the time. What could not be found out stands in the report as a gap. An input that differs from the checksum Ferrum has registered fails the report.

### Set it up

Run it on Ferrum's machine, as a user that may read the run folders (`FERRUM_WES_WORK_DIR`), but not as Ferrum's own user, so that Ferrum cannot reach the signing key.

```bash
pip install 'helios-audit>=0.4.1'
export HELIOS_KEY_PASSPHRASE=...        # protects the key file
helios key generate
helios ferrum-watch --url http://127.0.0.1:8080 --runs-dir "$FERRUM_WES_WORK_DIR" --token-file /etc/helios/ferrum-token
```

As a service: [`deploy/systemd/helios-ferrum-watch.service`](../deploy/systemd/helios-ferrum-watch.service). With the compose files: [`deploy/docker-compose.helios.yml`](../deploy/docker-compose.helios.yml).

The token decides which runs are seen: an administrator's token shows all, anyone else's only their own. Reports lie in `./helios-reports` unless `HELIOS_EXPORT__OUTPUT_DIR` says otherwise. Check one with `helios verify <report>.json`.

### What it proves, and what it does not

- **A change is noticed, not prevented.** One changed character in a report, and the check fails. The file itself can still be changed or deleted.
- **Whoever has the private key can sign again.** Keep it away from people who should not be able to, and give the public key to those who check.
- **The time is that of the machine.** No outside authority confirms it.
- **It covers what HELIOS can read.** Complete are WDL runs with miniwdl, Nextflow and Snakemake when HELIOS can read the run folder. For CWL and for WDL with Cromwell it does not know engine version and containers yet. From another machine the run folder cannot be read. The report says so in each case.
- **It says what ran, not that the result is right.**
- A run is sealed after it has ended. What changed on disk in between is not seen, except for inputs whose checksum Ferrum knows.

Results of real runs with their records: [`docs/evidence/`](evidence/).

---

*[← Documentation index](README.md)*
