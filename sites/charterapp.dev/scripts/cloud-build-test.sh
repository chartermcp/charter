#!/usr/bin/env bash
# Runs scripts/cloud-build.sh with fake cargo and topcoat so the asset copy
# can be checked without a compile. Laravel Cloud sets CARGO_TARGET_DIR.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
build_script="${here}/cloud-build.sh"
work=""

fail() {
  echo "cloud-build-test: $*" >&2
  exit 1
}

cleanup() {
  if [[ -n "$work" && -d "$work" ]]; then
    rm -rf "$work"
  fi
}
trap cleanup EXIT

# mode is "write" when the fakes should create release/assets, "skip" when they
# should exit successfully and leave no bundle.
prepare() {
  local mode="$1"
  cleanup
  work="$(mktemp -d)"
  mkdir -p "$work/scripts" "$work/bin"
  cp "$build_script" "$work/scripts/cloud-build.sh"
  cat >"$work/bin/cargo" <<EOF
#!/usr/bin/env bash
set -euo pipefail
if [[ "\${1:-}" == "build" && "$mode" == "write" ]]; then
  dir="\${CARGO_TARGET_DIR:-target}"
  dir="\${dir%/}/release/assets"
  mkdir -p "\$dir"
  printf '%s\n' cargo > "\$dir/marker"
fi
EOF
  cat >"$work/bin/topcoat" <<EOF
#!/usr/bin/env bash
set -euo pipefail
if [[ "\${1:-}" == "asset" && "$mode" == "write" ]]; then
  dir="\${CARGO_TARGET_DIR:-target}"
  dir="\${dir%/}/release/assets"
  mkdir -p "\$dir"
  printf '%s\n' topcoat > "\$dir/marker"
fi
EOF
  chmod +x "$work/bin/cargo" "$work/bin/topcoat"
}

assert_file() {
  local path="$1"
  local want="$2"
  local got
  [[ -f "$path" ]] || fail "missing ${path}"
  got="$(cat "$path")"
  [[ "$got" == "$want" ]] || fail "${path} is '${got}', want '${want}'"
}

prepare write
mkdir -p "$work/target/release/assets"
printf '%s\n' stale >"$work/target/release/assets/marker"
custom="${work}/custom-target"
CARGO_HOME="$work" CARGO_TARGET_DIR="${custom}/" bash "$work/scripts/cloud-build.sh"
assert_file "$work/dist/assets/marker" topcoat
assert_file "$work/target/release/assets/marker" stale

prepare write
env -u CARGO_TARGET_DIR CARGO_HOME="$work" bash "$work/scripts/cloud-build.sh"
assert_file "$work/dist/assets/marker" topcoat
assert_file "$work/target/release/assets/marker" topcoat

prepare skip
custom="${work}/missing-target"
set +e
CARGO_HOME="$work" CARGO_TARGET_DIR="$custom" bash "$work/scripts/cloud-build.sh" >"$work/out" 2>&1
status=$?
set -e
[[ "$status" -ne 0 ]] || fail "missing bundle should fail"
grep -F "cloud-build: asset bundle missing at ${custom}/release/assets" "$work/out" >/dev/null \
  || fail "expected missing-bundle message, got: $(cat "$work/out")"
[[ ! -e "$work/dist/assets" ]] || fail "dist/assets should stay absent when the bundle is missing"

echo "cloud-build-test: ok"
