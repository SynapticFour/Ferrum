<!-- SPDX-License-Identifier: Apache-2.0 -->
# The pathogen route (F2)

A human genome is reached through a DAC. A committee reads a project, decides, and issues a
grant for one researcher and one dataset; the node checks that grant and nothing else. That
is the right shape for data about a person, and it is the wrong shape for an isolate.

Nobody can consent on a *Klebsiella*'s behalf. The conditions on pathogen data come from the
country or the network that submitted it, and they arrive published beside the data as DUO
codes, not as a grant naming a reader. A node that only understands grants either refuses
all of it or opens all of it.

So Ferrum has a second route. A dataset listed in `[pathogen_access]` is decided by its
codes; every other dataset goes through the grant route exactly as before. They do not
overlap: the grant policy is told which dataset ids belong to the other route and abstains
for them, so a pathogen dataset is never refused for lacking a grant it was never meant to
have.

## What a node writes down

```toml
# Public INSDC isolates. Open means open: no token, no grant, no project.
[[pathogen_access.dataset]]
dataset_id = "typhi-public"
duo = ["DUO:0000004"]

# An Africa CDC project dataset. One project may read it, and whoever reads it owes
# results back to the resource.
[[pathogen_access.dataset]]
dataset_id = "agari-klebsiella"
duo = ["DUO:0000027", "DUO:0000029"]
projects = ["agari-amr-2026"]

# Shared for an outbreak, for one season.
[[pathogen_access.dataset]]
dataset_id = "cholera-2026"
duo = ["DUO:0000006", "DUO:0000025"]
use_until = "2027-06-30"
```

`dataset_id` is `drs_objects.dataset_id` — the same binding the grant route uses, so moving
a dataset from one route to the other is a configuration change, not a migration.

## What this node decides, and what it will not pretend to

| code | what it says | what the node does |
| --- | --- | --- |
| `DUO:0000004` | no restriction | anyone may read, signed in or not |
| `DUO:0000006` | health, medical or biomedical research | a reader with a valid token |
| `DUO:0000025` | time limit on use | refuses after `use_until` |
| `DUO:0000026` | user-specific restriction | `sub` has to be in `users` |
| `DUO:0000027` | project-specific restriction | a `project:<id>` scope from `projects` |
| `DUO:0000019` | publication required | allowed, recorded as an obligation |
| `DUO:0000029` | return results to the resource | allowed, recorded as an obligation |

Three rules decide everything else:

**A code this node does not decide is a refusal.** `DUO:0000011` forbids
population-origins research; `DUO:0000015` forbids general methods research. Those are
conditions on what a reader may *do*, and no node can check them. The read is refused and
the message names the code, so an operator reads "this node does not decide DUO:0000011"
rather than wondering why someone got in. Silence is not consent.

**An obligation is not a permission test.** Publication and return-of-results say what the
reader owes afterwards. The node allows the read and records the obligation in its log,
instead of either pretending to enforce it or dropping it silently.

**A claim a reader makes about themselves proves nothing.** A project is proved by the
scope `project:<id>`, which the reader's broker issues. A request header saying "I am on
project X" is not evidence and is not read.

Two more refusals follow from the same thinking: a dataset on this route with **no** DUO
code is refused (somebody forgot to write the conditions down, and that must not read as
"no conditions"), and `DUO:0000025` without a readable `use_until` date is refused rather
than lasting forever.

Admins pass, as they do in every other policy here. This is an access rule, not a seal.

## What it is not

It is not consent management. It does not decide who may *write*; ingest rules do that. It
does not read DUO codes out of a metadata service — the conditions are configuration a
human wrote, so that an operator can be asked why a dataset is open, and answer.

And it is not certification of anything. The codes above are the codes this build decides;
everything else refuses, which is the only safe direction for a list that will grow.

Tests: `crates/ferrum-drs-policy/src/duo.rs` (each code and each refusal) and
`crates/ferrum-drs-policy/tests/pathogen_duo.rs` (the two routes on a real repository,
including that this route changes no decision that is not its to make).
