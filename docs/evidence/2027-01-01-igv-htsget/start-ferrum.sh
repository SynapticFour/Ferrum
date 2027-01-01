#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Test server with a throwaway secret, on this computer only.
T=$PWD/srv; rm -rf $T; mkdir -p $T/home $T/objects
cat >$T/config.toml <<X
bind = "127.0.0.1:18080"
[auth]
require_auth = true
require_passport_for_bytes = true
jwt_secret = "0123456789abcdef0123456789abcdef"
[africa]
offline_first = true
sqlite_path = "$T/ferrum.db"
objects_path = "$T/objects"
[database]
driver = "sqlite"
sqlite_path = "$T/ferrum.db"
run_migrations = true
[storage]
backend = "local"
base_path = "$T/objects"
[security]
allowed_origins = ["http://127.0.0.1:18090"]
X
cd $T; HOME=$T/home FERRUM_CONFIG=$T/config.toml FERRUM_PUBLIC_BASE_URL=http://127.0.0.1:18080 setsid "$FERRUM_GATEWAY_BIN" >$T/log 2>&1 & echo $! >$PWD/pid
