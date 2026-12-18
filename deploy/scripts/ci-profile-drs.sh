#!/usr/bin/env bash
# ADR-043 profile `drs`. The steps are in ci-profile.sh (shared with `edge`).
exec bash "$(dirname "$0")/ci-profile.sh" drs "$@"
