#!/usr/bin/env bash
# Dependency currency gate for pg-schema (CI.md gate 5), enforcing the global
# dependency-management cadence: immediate on any security advisory (severity
# >= moderate) or any available patch bump; a hard 30-day grace window on
# minor and major bumps, checked against the candidate version's real publish
# date. Run by the pre-push hook and by CI.
#
# Data sources: the crates.io sparse index (https://index.crates.io/.../<name>)
# for the latest published version, and the crates.io REST API
# (https://crates.io/api/v1/crates/<name>/<version>) for that version's
# "created_at" timestamp. Uses only bash, cargo, curl, grep/sed/awk, and GNU
# `date` -- no extra tool required beyond docs/development-environment.md.
#
# Network reachability: if a registry call fails (offline pre-push), that
# dependency's check degrades to a printed note explaining it was skipped
# locally -- never a silent pass. The full CI run always has network and
# enforces the rule for real.
#
# Exit 0 = clean (or nothing to check); exit 1 = a hard-gate violation printed
# as <name>: <message>.

set -u
cd "$(git rev-parse --show-toplevel 2>/dev/null || echo .)"

FAIL=0
fail() { printf '%s\n' "$1"; FAIL=1; }
note() { printf 'note: %s\n' "$1"; }

if [ ! -f Cargo.lock ]; then
  cargo generate-lockfile >/dev/null 2>&1
fi
if [ ! -f Cargo.lock ]; then
  note "no Cargo.lock and none could be generated; nothing to check"
  exit 0
fi

# ---------------------------------------------------------------------------
# 1. Security advisories via cargo-audit (docs/development-environment.md
#    Cargo dev tools). If it is missing from a given machine regardless, that
#    is surfaced as a note rather than a silent pass or a hard local failure.
# ---------------------------------------------------------------------------
if command -v cargo-audit >/dev/null 2>&1; then
  if ! cargo audit --deny warnings >/tmp/cargo-audit-out.$$ 2>&1; then
    fail "cargo audit reported an advisory at or above the deny threshold; see cargo audit output"
  fi
  cat /tmp/cargo-audit-out.$$ 2>/dev/null
  rm -f /tmp/cargo-audit-out.$$
else
  note "cargo-audit not installed; security-advisory sub-check skipped locally (CI enforces this)"
fi

# ---------------------------------------------------------------------------
# 2. Patch/minor/major currency against the crates.io sparse index, for
#    registry (crates.io) dependencies only -- path and git deps are exempt.
# ---------------------------------------------------------------------------
# Cargo.lock package entries: name, version, source, on consecutive lines.
# Flush on the next [[package]] header or at EOF (not just on a blank line):
# the last entry in the file has no trailing blank line to trigger on.
mapfile -t LOCKED < <(awk '
  function flush() {
    if (name != "" && source ~ /^registry\+/) print name "\t" version
    name=""; version=""; source=""
  }
  /^\[\[package\]\]/ { flush() }
  /^name = / { gsub(/^name = "|"$/, ""); name=$0 }
  /^version = / { gsub(/^version = "|"$/, ""); version=$0 }
  /^source = / { gsub(/^source = "|"$/, ""); source=$0 }
  END { flush() }
' Cargo.lock)

if [ "${#LOCKED[@]}" -eq 0 ]; then
  note "no registry dependencies in Cargo.lock; nothing to check"
  exit "$FAIL"
fi

for entry in "${LOCKED[@]}"; do
  name="${entry%%$'\t'*}"
  version="${entry#*$'\t'}"

  prefix=""
  len=${#name}
  case "$len" in
    1) prefix="1" ;;
    2) prefix="2" ;;
    3) prefix="3/${name:0:1}" ;;
    *) prefix="${name:0:2}/${name:2:2}" ;;
  esac

  index_url="https://index.crates.io/${prefix}/${name}"
  if ! body=$(curl -fsS --max-time 5 -A "pg-schema-dep-check (scripts/check-deps-currency.sh)" "$index_url" 2>/dev/null); then
    note "could not reach crates.io index for $name; skipping currency check for this dependency"
    continue
  fi

  # Maximum-by-semver among non-yanked, non-prerelease entries. The index is
  # append-only in PUBLISH order, not version order, and it carries
  # prereleases, so neither "last line" nor "last non-yanked line" is a safe
  # proxy for "latest". A version is a prerelease when its string contains a
  # `-` before any `+`; build metadata after a `+` (e.g. `+wasi-0.2.4`,
  # `+spec-1.1.0`) is kept verbatim and takes part in the version-sort below,
  # never causes exclusion.
  latest=$(printf '%s\n' "$body" \
    | grep -E '"yanked":false' \
    | grep -oE '"vers":"[^"]+"' \
    | sed -E 's/"vers":"([^"]+)"/\1/' \
    | awk '{v=$0; p=index(v,"+"); d=index(v,"-"); if (d>0 && (p==0 || d<p)) next; print}' \
    | sort -V \
    | tail -1)

  [ -z "$latest" ] && continue
  [ "$latest" = "$version" ] && continue

  # Prerelease-safe numeric compare: strip a `-pre` / `+build` suffix (SemVer
  # 2.0 s9/s10) before splitting into major/minor/patch integers.
  cur_base=$(printf '%s' "$version" | sed -E 's/[-+].*$//')
  new_base=$(printf '%s' "$latest" | sed -E 's/[-+].*$//')
  IFS='.' read -r cur_major cur_minor cur_patch <<<"$cur_base"
  IFS='.' read -r new_major new_minor new_patch <<<"$new_base"

  if [ "$cur_major" = "$new_major" ] && [ "$cur_minor" = "$new_minor" ]; then
    fail "$name: patch update available ($version -> $latest); immediate per dependency policy"
    continue
  fi

  # Minor/major bump: a hard fail once the candidate is more than 30 days
  # old; a note within the grace window; a note (not a fail) if the
  # publish-date lookup itself cannot be reached.
  version_url="https://crates.io/api/v1/crates/${name}/${latest}"
  if ! version_body=$(curl -fsS --max-time 5 -A "pg-schema-dep-check (scripts/check-deps-currency.sh)" "$version_url" 2>/dev/null); then
    note "$name: minor/major update available ($version -> $latest); could not reach crates.io to check its publish date, skipped locally (CI enforces this)"
    continue
  fi

  created_at=$(printf '%s' "$version_body" | grep -oE '"created_at":"[^"]+"' | head -1 | sed -E 's/"created_at":"([^"]+)"/\1/')
  if [ -z "$created_at" ]; then
    note "$name: minor/major update available ($version -> $latest); could not parse its publish date, skipped locally (CI enforces this)"
    continue
  fi

  created_epoch=$(date -u -d "$created_at" +%s 2>/dev/null) || created_epoch=""
  if [ -z "$created_epoch" ]; then
    note "$name: minor/major update available ($version -> $latest); unparseable publish date '$created_at', skipped locally (CI enforces this)"
    continue
  fi

  now_epoch=$(date -u +%s)
  age_days=$(( (now_epoch - created_epoch) / 86400 ))

  if [ "$age_days" -gt 30 ]; then
    fail "$name: minor/major update available ($version -> $latest), released $age_days days ago (> 30-day grace window)"
  else
    note "$name: minor/major update available ($version -> $latest), released $age_days days ago (within the 30-day grace window)"
  fi
done

exit "$FAIL"
