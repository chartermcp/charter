#!/usr/bin/env bash
set -euo pipefail

input=$(cat)
conv_id=$(jq -r '.conversation_id // empty' <<<"$input" | tr -cd '[:alnum:]_-')
file_path=$(jq -r '.file_path // empty' <<<"$input")

if [[ -z "$conv_id" || -z "$file_path" ]]; then
  exit 0
fi

case "$file_path" in
  */.agents/skills/rust-skills/*|.agents/skills/rust-skills/*)
    exit 0
    ;;
  *.rs|*/Cargo.toml|Cargo.toml)
    marker="${TMPDIR:-/tmp}/cursor-rust-skills-${conv_id}.txt"
    printf '%s\n' "$file_path" >> "$marker"
    ;;
esac

exit 0
