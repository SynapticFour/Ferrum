<!-- SPDX-License-Identifier: Apache-2.0 -->
# The lean node

One Ferrum process, SQLite, files on the local disk, Caddy in front of it for TLS. That is
the whole node. It serves DRS, Beacon, htsget and Crypt4GH, it writes its own audit trail,
and it runs on a 1 GB machine.

It exists for two situations:

- An institute that wants its own node and has no platform team. Nobody has to operate
  Postgres, an object store or a service mesh to hold their own data.
- The second node of a federation. The first node is usually the big one; a partner who
  only needs to hold their own samples and answer queries about them does not need its
  twin.

## What it is not

WES, TES, TRS, Passports, cohorts and workspaces are not in this image. A node that runs
workflows or issues visas runs the full profile, `deploy/docker-compose.yml`. The lean node
can **accept** visas from other brokers (see `TRUSTED_ISSUERS` below) — it just does not
mint them.

Nor is it a cluster: one process, one disk. It is backed up by copying one volume, and it
goes down while that disk does.

## Start it

```sh
cd deploy/lean-node
cp .env.example .env     # five lines to fill in
$EDITOR .env
docker compose up -d
```

Caddy fetches the certificate for `NODE_DOMAIN` by itself, so that name has to point at
the machine and ports 80 and 443 have to reach it before the first start.

Check it:

```sh
curl -fsS https://$NODE_DOMAIN/health
curl -fsS https://$NODE_DOMAIN/ga4gh/drs/v1/service-info
```

## The five decisions it asks you to make

| Setting | What it decides |
| --- | --- |
| `FERRUM_IMAGE` | Which build runs. Pin a digest for a node you run for real: a tag can move under you. |
| `NODE_DOMAIN` | The name the node answers on, the name in its DRS ids, and the certificate Caddy fetches. Changing it later changes the ids. |
| `NODE_NAME`, `NODE_JURISDICTION` | Who this node is in its own audit trail, and under whose law it holds data. They are written into every audit entry, so an auditor can tell this node's records from a partner's. |
| `BROKER_ISSUER`, `BROKER_JWKS_URL` | The broker your researchers sign in at. The node verifies tokens against that JWKS and accepts nothing else unless you list more below. |
| `TRUSTED_ISSUERS` | Brokers of other nodes this one accepts, as `issuer=jwks_url` pairs separated by commas. This is what makes the node a federation member rather than an island. Empty is the right value for a node whose researchers all sign in at its own broker. |

Two things are not optional and have no setting: objects are Crypt4GH-encrypted at rest
with a key that stays on this node's disk, and an upload that is not what it claims to be
does not become a DRS object (`FERRUM_INGEST__CONTENT_CHECK=reject`).

## The memory budget

Two numbers, and they say different things.

**Measured: 19 MB.** A node at rest and under light traffic (service-info, the DRS
catalog, health) reaches a peak resident size of about 19 MB. That is not an estimate:
`check-memory.sh` starts a node the way the compose file starts it, puts requests through
it, and reads the highest resident memory the kernel recorded for the process (`VmHWM`).
The check fails above **128 MB**, which is tight enough to catch a regression.

**Capped: 512 MB.** `mem_limit` in the compose file gives the container room for the work
the figure above does not cover — streaming large files to several readers. Ferrum's own
warning threshold (`LEAN_NODE_MEMORY_WARN`) sits at 80 % of it.

```sh
bash deploy/lean-node/check-memory.sh
```

CI runs it on every change, in the `Profile edge` job, on the binary that job has already
built, and writes the figure into the run summary — so a slow climb across releases is
visible, and the number in this file cannot quietly stop being true.

What it does not prove: a node under real load. It walks the paths a lean node is for, on
a small file. A node that serves whole genomes to many readers at once needs more, and
sizing that is the operator's job — but it starts from a figure that someone measured.

If you raise `LEAN_NODE_MEMORY`, raise `LEAN_NODE_MEMORY_WARN` with it. Raising
`LEAN_NODE_BUDGET_MB` is a decision about what this node is allowed to become, not a way
to make a red check green.

## Backing it up

Everything the node cannot rebuild is in one volume, `node-data`: the SQLite database, the
objects, and the Crypt4GH key.

```sh
docker compose stop ferrum
docker run --rm -v ferrum-lean-node_node-data:/data -v "$PWD:/out" alpine \
  tar czf /out/node-data-$(date +%F).tar.gz -C /data .
docker compose start ferrum
```

The key is in that archive. An archive of this volume is as sensitive as the objects
themselves: keep it where you would keep the objects.

## Removing it

```sh
docker compose down            # keeps the data
docker compose down -v         # deletes the data, the objects and the key, for good
```
