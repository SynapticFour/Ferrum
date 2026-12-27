#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
#
# Has CI passed for the commit you are about to tag?
#
# CI here is workflow_dispatch-only, by the owner's decision and his CI budget. That is
# a defensible trade -- a run per pull request costs more than it returns on a private
# repository with one author -- but it leaves "green" meaning "someone remembered to
# click". release.yml and ghcr.yml now refuse to publish anything for a tagged commit
# without a successful CI run, which closes it at the boundary that matters.
#
# Those gates fire after the tag exists, though. A tag is meant to be permanent, and
# finding out at that point means deleting one or skipping a version, which is exactly
# the sort of thing that confuses whoever reads the history later. So: ask first, here,
# before the tag is pushed. Same single CI run, asked at the point where the answer is
# still free.
#
#   deploy/scripts/pre-tag-gate.sh                 # HEAD of the current branch
#   deploy/scripts/pre-tag-gate.sh <sha-or-ref>
#   deploy/scripts/pre-tag-gate.sh --run <branch>  # dispatch CI and wait for it
set -euo pipefail
cd "$(dirname "$0")/../.."

repo="${FERRUM_REPO:-SynapticFour/Ferrum}"
dispatch_branch=""
target=""
tag=""

# Refuse what is not understood, rather than taking the last word for a commit.
#
# On 2026-12-27 this was pasted into a macOS zsh as
#
#   deploy/scripts/pre-tag-gate.sh          # must say "safe to tag"
#
# An interactive zsh does not treat `#` as a comment unless interactive_comments is
# set, so every word of that note arrived as an argument -- and the old loop quietly
# kept the last one, leaving `git rev-parse sagen` to fail with something about an
# ambiguous argument. The gate never ran. The release was fine only because the same
# check runs again inside release.yml and ghcr.yml, which is what defence in depth is
# for; but a gate that can be silently skipped is a gate whose green means nothing.
while [ $# -gt 0 ]; do
  case "$1" in
    --run) dispatch_branch="${2:?--run needs a branch}"; shift 2 ;;
    --tag) tag="${2:?--tag needs a tag name}"; shift 2 ;;
    -h|--help) sed -n '3,20p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    -*) echo "pre-tag-gate: unknown option $1" >&2; exit 2 ;;
    *)
      if [ -n "$target" ]; then
        echo "pre-tag-gate: more than one commit given ($target, $1)." >&2
        echo "pre-tag-gate: if you pasted a trailing '# comment', note that an" >&2
        echo "              interactive zsh passes it along as arguments." >&2
        exit 2
      fi
      target="$1"; shift ;;
  esac
done

if [ -n "$dispatch_branch" ]; then
  target="$(git rev-parse "origin/$dispatch_branch" 2>/dev/null || git rev-parse "$dispatch_branch")"
else
  target="$(git rev-parse "${target:-HEAD}")"
fi

short="${target:0:12}"
echo "pre-tag-gate: commit $short"

# The version every service-info will announce. One place says it; a tag that
# disagrees with it ships a host that tells federation peers the wrong version, which
# is what v0.5.13 through v0.5.16 did. Pass the tag to have it checked here too; the
# release workflows check it regardless.
workspace_version() {
  sed -n '/^\[workspace.package\]/,/^\[/p' Cargo.toml \
    | sed -n 's/^version = "\(.*\)"$/\1/p' | head -1
}
if [ -n "${tag:-}" ]; then
  want="${tag#v}" got="$(workspace_version)"
  if [ "$got" != "$want" ]; then
    echo "pre-tag-gate: tag $tag wants version $want, [workspace.package] says $got." >&2
    echo "              Every service-info would announce $got. Bump Cargo.toml first." >&2
    exit 1
  fi
  echo "pre-tag-gate: the services will announce $got"
fi

conclusions() {
  gh api "repos/$repo/actions/workflows/ci.yml/runs?head_sha=$target&per_page=50" \
    --jq '[.workflow_runs[] | select(.conclusion != null) | .conclusion] | join(" ")' 2>/dev/null || true
}

got="$(conclusions)"
if printf '%s' "$got" | grep -qw success; then
  echo "pre-tag-gate: CI passed for $short -- safe to tag"
  exit 0
fi

if [ -z "$dispatch_branch" ]; then
  echo "pre-tag-gate: no successful CI run for $short${got:+ (conclusions so far: $got)}" >&2
  echo "pre-tag-gate: run it before tagging --" >&2
  echo "  deploy/scripts/pre-tag-gate.sh --run <branch>" >&2
  echo "pre-tag-gate: tagging now would spend the version number on an unproven commit;" >&2
  echo "              release.yml and ghcr.yml would refuse to publish it anyway." >&2
  exit 1
fi

echo "pre-tag-gate: dispatching CI on $dispatch_branch for $short"
gh api -X POST "repos/$repo/actions/workflows/ci.yml/dispatches" -f "ref=$dispatch_branch" >/dev/null

# Ferrum's CI is a long one. Poll rather than guess, and say what it is doing, so an
# unattended run leaves a record of how far it got.
deadline=$(( $(date +%s) + ${PRE_TAG_GATE_TIMEOUT:-5400} ))
while [ "$(date +%s)" -lt "$deadline" ]; do
  sleep 60
  status="$(gh api "repos/$repo/actions/workflows/ci.yml/runs?head_sha=$target&per_page=10" \
    --jq '[.workflow_runs[] | "\(.status):\(.conclusion // "-")"] | join(" ")' 2>/dev/null || true)"
  echo "pre-tag-gate: $(date -u +%H:%M:%S)Z  $status"
  case "$status" in
    *success*) echo "pre-tag-gate: CI passed for $short -- safe to tag"; exit 0 ;;
    *failure*|*cancelled*|*timed_out*)
      echo "pre-tag-gate: CI did not pass for $short -- do not tag this commit" >&2
      exit 1 ;;
  esac
done

echo "pre-tag-gate: gave up waiting for CI on $short after ${PRE_TAG_GATE_TIMEOUT:-5400}s." >&2
echo "pre-tag-gate: this says nothing about whether it passed -- check and run again." >&2
exit 1
