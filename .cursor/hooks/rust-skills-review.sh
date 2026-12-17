#!/usr/bin/env bash
set -euo pipefail

input=$(cat)
status=$(jq -r '.status // empty' <<<"$input")
conv_id=$(jq -r '.conversation_id // empty' <<<"$input" | tr -cd '[:alnum:]_-')
loop_count=$(jq -r '.loop_count // 0' <<<"$input")

if [[ -z "$conv_id" ]]; then
  echo '{}'
  exit 0
fi

marker="${TMPDIR:-/tmp}/cursor-rust-skills-${conv_id}.txt"

if [[ ! -f "$marker" ]]; then
  echo '{}'
  exit 0
fi

files=$(sort -u "$marker")
rm -f "$marker"

if [[ "$status" != "completed" || "$loop_count" != "0" || -z "$files" ]]; then
  echo '{}'
  exit 0
fi

file_list=$(printf '%s\n' "$files" | sed 's/^/- /')

jq -n --arg files "$file_list" '{
  followup_message: (
    "Run a final `/rust-skills` review (`.agents/skills/rust-skills/SKILL.md`) on the Rust/Cargo files modified in this task:\n\n"
    + $files
    + "\n\nOpen the relevant rule files in `.agents/skills/rust-skills/rules/`, fix any issues found (citing rule IDs), and verify with `cargo clippy --all-targets` and `cargo test` if you make edits. If everything is clean, briefly confirm."
  )
}'
