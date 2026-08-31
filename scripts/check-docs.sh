#!/usr/bin/env bash
# Docs lint for the pg-schema SDD corpus.
# Mechanized regression guard for the finding classes the readiness audits caught:
# dead cross-references, stale markers, canonical-name drift, broken diagrams,
# traceability coverage. Gate in docs/standards/CI.md; run by the pre-push hook
# and by the amendment protocol (AGENTS.md, Documents lifecycle).
#
# Default mode skips the PlantUML deep-syntax check (JVM startup cost paid on
# every invocation for a check whose payoff is real but infrequent); pass
# -f/--full to also run it. Per-task/per-stage runs during a feature's
# implementation should use the default mode; run --full once after a
# feature's last tasks.md task, before closing out that spec (CI.md gate 5a).
#
# Exit 0 = clean; exit 1 = findings printed as <file>:<line>: <message>;
# exit 2 = unrecognized argument.

set -u
cd "$(git rev-parse --show-toplevel 2>/dev/null || echo .)"

FULL=0
for arg in "$@"; do
  case "$arg" in
    -f|--full) FULL=1 ;;
    *)
      printf 'check-docs: unknown argument: %s (usage: check-docs.sh [-f|--full])\n' "$arg" >&2
      exit 2
      ;;
  esac
done

FAIL=0
fail() { printf '%s\n' "$1"; FAIL=1; }

# Scope: tracked docs only; the fix-plan is a historical findings record and tmp/ is scratch.
mapfile -t DOC_FILES < <(git ls-files '*.md' '*.puml' 2>/dev/null \
  | grep -v -e '^plans/plan-readiness-fixes\.md$' -e '^tmp/' -e '^specs/\.template/')
mapfile -t TEMPLATE_FILES < <(git ls-files 'specs/.template/*.md' 2>/dev/null)
[ "${#DOC_FILES[@]}" -eq 0 ] && { printf 'check-docs: no tracked doc files found (not a repo?)\n'; exit 1; }

# ---------------------------------------------------------------------------
# 1. Dead path references: repo-path-like tokens cited in docs must exist,
#    unless they are planned artifacts authored later by tasks (allowlist).
# ---------------------------------------------------------------------------
PLANNED_PATHS=(
  'docs/reference/model-files.md'   # authored by reverse-engineering task 1
  'docs/reference/app-config.md'    # authored by connection-management task 9
  'docs/reference/translations.md'  # authored by i18n task 1
  'scripts/check-deps-currency.sh'  # lands with the workspace scaffold (CI.md)
)
is_planned() {
  local p="$1"
  for a in "${PLANNED_PATHS[@]}"; do [ "$p" = "$a" ] && return 0; done
  # Shape docs are authored by implementation tasks; the blanket exemption
  # expires the moment docs/reference/ exists — from then on only the explicit
  # PLANNED_PATHS entries (pruned as they land) pass.
  [ ! -d docs/reference ] && case "$p" in docs/reference/*) return 0 ;; esac
  return 1
}
while IFS=: read -r file line path; do
  path="${path%.}"  # the extraction class admits no closing punctuation except a trailing period
  [ -z "$path" ] && continue
  # Skip placeholders, globs, and truncated tokens (a glob like adr-*.md loses
  # its tail to the extraction regex and surfaces as a trailing '-' or '/').
  case "$path" in *'<'*|*'*'*|*'…'*|*-|*/) continue ;; esac
  [ -e "$path" ] && continue
  is_planned "$path" && continue
  fail "$file:$line: dead path reference: $path"
done < <(grep -nEo '(docs|specs|fixtures|scripts|plans|crates)/[A-Za-z0-9._/<>-]+' \
          "${DOC_FILES[@]}" /dev/null | grep -v '^[^:]*:[0-9]*:crates/')

# ---------------------------------------------------------------------------
# 2. Stale / banned markers.
# ---------------------------------------------------------------------------
BANNED='once authored|to be authored|future dedicated spec|provisional: not yet|psqldef'
while IFS= read -r hit; do
  fail "$hit: banned stale marker"
done < <(grep -nEi "$BANNED" "${DOC_FILES[@]}" /dev/null)

# ---------------------------------------------------------------------------
# 3. Canonical crate names (AGENTS.md crate map).
# ---------------------------------------------------------------------------
# Known drift names (historical) fail anywhere; crates/<name> paths must be canonical.
while IFS= read -r hit; do
  fail "$hit: non-canonical crate name (canonical: core, adapter-pg, adapter-fs, adapter-secrets, adapter-config, ui, app)"
done < <({ grep -nEo 'adapter-(db|postgres|storage)\b' "${DOC_FILES[@]}" "${TEMPLATE_FILES[@]}" /dev/null;
           grep -nEo 'crates/[a-z-]+' "${DOC_FILES[@]}" "${TEMPLATE_FILES[@]}" /dev/null \
             | grep -vE ':crates/(core|adapter-pg|adapter-fs|adapter-secrets|adapter-config|ui|app)$' \
             | grep -vE ':crates/[a-z-]*-$'; })  # trailing '-' = a crates/adapter-* glob truncated at '*'

# ---------------------------------------------------------------------------
# 4. X11 mentions: allowed only in explicit exclusion phrasing (and ADR-013's
#    own option analysis, where the alternative is described).
# ---------------------------------------------------------------------------
while IFS= read -r hit; do
  fail "$hit: X11 mention outside exclusion phrasing (Wayland-only, ADR-013)"
done < <(grep -n 'X11' "${DOC_FILES[@]}" /dev/null \
          | grep -vE '^docs/adr/adr-013-platform-baseline-wayland-qt65\.md:' \
          | grep -viE 'no X11|X11-specific|X11 code|X11 development|X11 detection|X11 fallbacks|X11 session|Wayland-only|Wayland only')

# ---------------------------------------------------------------------------
# 5. ADR references stay within the authored set.
# ---------------------------------------------------------------------------
MAX_ADR=$(ls docs/adr/adr-*.md 2>/dev/null | sed -E 's/.*adr-0*([0-9]+)-.*/\1/' | sort -n | tail -1)
if [ -n "${MAX_ADR:-}" ]; then
  while IFS= read -r hit; do
    n=$(printf '%s' "$hit" | sed -E 's/.*ADR-0*([0-9]+).*/\1/')
    [ "$n" -gt "$MAX_ADR" ] && fail "$hit: references ADR beyond the authored set (max ADR-$MAX_ADR)"
  done < <(grep -nEo 'ADR-[0-9]{3}' "${DOC_FILES[@]}" /dev/null | sort -u)
fi

# ---------------------------------------------------------------------------
# 6. Traceability coverage: every FR and every spec directory appears in the matrix.
# ---------------------------------------------------------------------------
if [ -f docs/traceability.md ]; then
  while IFS= read -r fr; do
    grep -q "$fr" docs/traceability.md || fail "docs/traceability.md:1: missing $fr"
  done < <(grep -oE 'FR-[0-9]{3}' docs/prd.md | sort -u)
  for d in specs/*/; do
    [ -d "$d" ] || continue
    slug=$(basename "$d")
    [ "$slug" = ".template" ] && continue
    grep -q "specs/$slug/" docs/traceability.md \
      || fail "docs/traceability.md:1: spec directory unmapped: specs/$slug/"
  done
else
  fail "docs/traceability.md:1: file missing"
fi

# ---------------------------------------------------------------------------
# 7. Mermaid fences balanced (every file's total ``` count is even).
# ---------------------------------------------------------------------------
for f in docs/mermaid/*.md; do
  [ -e "$f" ] || continue
  n=$(grep -c '^```' "$f")
  [ $((n % 2)) -ne 0 ] && fail "$f:1: unbalanced code fences ($n)"
done

# ---------------------------------------------------------------------------
# 8. PlantUML structure: @startuml/@enduml pairing (always, cheap, no JVM
#    cost). Full syntax check via the plantuml binary only in --full mode
#    (optional, per Dev Tooling Policy) -- opt-in because of its JVM startup
#    cost; see the header comment for when to pass -f/--full.
# ---------------------------------------------------------------------------
for f in docs/c4/*.puml docs/c4/platform/*.puml; do
  [ -e "$f" ] || continue
  s=$(grep -c '@startuml' "$f"); e=$(grep -c '@enduml' "$f")
  [ "$s" -eq 1 ] && [ "$e" -eq 1 ] || fail "$f:1: expected exactly one @startuml/@enduml pair (got $s/$e)"
done
if [ "$FULL" -eq 1 ]; then
  PUML_FILES=()
  for f in docs/c4/*.puml docs/c4/platform/*.puml; do [ -e "$f" ] && PUML_FILES+=("$f"); done
  if command -v plantuml >/dev/null 2>&1 && [ "${#PUML_FILES[@]}" -gt 0 ]; then
    # -Djava.awt.headless=true: plantuml's own CLI touches AWT during option
    # parsing even for -checkonly (no image rendering happens), which
    # otherwise fails hard on a machine with no X server (development-
    # environment.md's own promise that a headless/minimal-WM machine can run
    # the suite). JAVA_TOOL_OPTIONS is read by the JVM itself, so it reaches
    # plantuml through its distro wrapper script with no wrapper changes.
    JAVA_TOOL_OPTIONS="-Djava.awt.headless=true" plantuml -checkonly "${PUML_FILES[@]}" >/dev/null 2>&1 \
      || fail "docs/c4:1: plantuml -checkonly reported syntax errors (run it directly for detail)"
  elif ! command -v plantuml >/dev/null 2>&1; then
    printf 'note: plantuml not installed - .puml deep syntax check skipped\n'
  fi
fi

# ---------------------------------------------------------------------------
if [ "$FAIL" -eq 0 ]; then
  printf 'check-docs: clean (%d files)\n' "${#DOC_FILES[@]}"
fi
exit "$FAIL"
