# Licensing history

Ferrum was published under the Business Source License 1.1 up to and including tag `v0.3.10`. From the relicensing commit below on, the code is published under the Apache License, Version 2.0.

| Event | Tag or commit | Date | `LICENSE` sha256 |
|---|---|---|---|
| Last release under BUSL-1.1 | tag `v0.3.10` → commit `0bc901bff9e5f0e25f9ffe75b9858f5d7a47723e` (tag object `ac4c53c21faf544588587c9a0769d1eff4704f1a`) | 2026-10-19 | `3b42b958baa78c10b4bd4cef46d12774684afc93190a9adabbb9d649ff16c3c1` |
| Relicensing commit | `1642a36f66f35fc3ba9c0db5e07725ab551c8385` "docs(licence): publish under Apache-2.0 instead of BUSL-1.1" | 2026-11-14 | `cfc7749b96f63bd31c3c42b5c471bf756814053e847c10f3eb003417bc523d30` |
| First release under Apache-2.0 | tag `v0.3.11` → commit `4a558d7ae1c1f0b9a36b1a0b21d7f52c94173e51` (tag object `f401fa32e494d7598217f1eb3d86510bc6b92c84`) | 2026-11-20 | `cfc7749b96f63bd31c3c42b5c471bf756814053e847c10f3eb003417bc523d30` |

The BUSL-1.1 text of `v0.3.10` names Apache License, Version 2.0 as its Change License, with a Change Date four years from the release date of each version.

## How to check

```sh
git show v0.3.10:LICENSE | sha256sum   # BUSL-1.1
git show v0.3.11:LICENSE | sha256sum   # Apache-2.0
git show main:LICENSE | sha256sum      # Apache-2.0, same hash as v0.3.11
```

## History on `main`

The history of `main` starts at commit `93787c4e8bd9ffbdd3329ff73b826b6a433a12f0` (tag `v0.3.26`, 2026-12-14). It has no parent. The tags up to `v0.3.25` stay published and point to the earlier history, but they are not ancestors of `main`. Every commit on `main` is published under Apache-2.0.
