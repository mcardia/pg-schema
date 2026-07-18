#!/usr/bin/env bash
# Installs pg-schema's tracked git hooks (scripts/hooks/*) into the real git
# hooks directory for the current clone. Run once after cloning or whenever
# scripts/hooks/ changes; the hooks directory is never tracked by git, so
# this copy step is how the committed hook becomes active (docs/standards/CI.md).

set -euo pipefail
repo_root="$(git rev-parse --show-toplevel)"
src_dir="$repo_root/scripts/hooks"

# Resolved via --git-path (not a hardcoded .git/hooks) so this works from a
# linked worktree too: hooks are shared from the common git dir, which a
# worktree checkout does not have at its own .git/hooks.
dst_dir="$(git -C "$repo_root" rev-parse --git-path hooks)"
case "$dst_dir" in
  /*) ;;
  *) dst_dir="$repo_root/$dst_dir" ;;
esac
mkdir -p "$dst_dir"

for hook in "$src_dir"/*; do
  name="$(basename "$hook")"
  install -m 0755 "$hook" "$dst_dir/$name"
  printf 'installed %s -> %s/%s\n' "$hook" "$dst_dir" "$name"
done
