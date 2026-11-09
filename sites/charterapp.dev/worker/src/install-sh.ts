/**
 * Body for `GET /install.sh` (`curl | sh`). Client-side shell still does the
 * download; this module is the single source for that script text.
 */

export const DOWNLOADS_BASE_URL = "https://downloads.charterapp.dev";

const BASE_URL_PLACEHOLDER = "__CHARTER_DOWNLOADS_BASE_URL__";

// Placeholder is substituted at request time. Keep POSIX sh for macOS /bin/sh.
const INSTALL_SH_TEMPLATE = `#!/bin/sh
# Install the latest Charter release binary from ${BASE_URL_PLACEHOLDER}.
#
#   curl -fsSL https://charterapp.dev/install.sh | sh
#
# Optional environment:
#   CHARTER_INSTALL_DIR  Install directory (default: ~/.local/bin)
#   CHARTER_VERSION      Pin a version (e.g. 1.0.0-alpha.2); skips latest.json
#   CHARTER_BASE_URL     Override CDN base (default: ${BASE_URL_PLACEHOLDER})

set -eu

BASE_URL="\${CHARTER_BASE_URL:-${BASE_URL_PLACEHOLDER}}"
INSTALL_DIR="\${CHARTER_INSTALL_DIR:-\${HOME}/.local/bin}"

die() {
  echo "charter-install: \$*" >&2
  exit 1
}

need() {
  command -v "\$1" >/dev/null 2>&1 || die "need \\\`\$1\\\` on PATH"
}

need curl
need tar
need mktemp

# sha256sum (GNU) or shasum -a 256 (macOS).
if command -v sha256sum >/dev/null 2>&1; then
  sha256_file() { sha256sum "\$1" | awk '{ print \$1 }'; }
elif command -v shasum >/dev/null 2>&1; then
  sha256_file() { shasum -a 256 "\$1" | awk '{ print \$1 }'; }
else
  die "need \\\`sha256sum\\\` or \\\`shasum\\\` on PATH"
fi

detect_target() {
  os=\$(uname -s)
  arch=\$(uname -m)
  case "\$os" in
    Linux)
      case "\$arch" in
        x86_64 | amd64) echo x86_64-unknown-linux-musl ;;
        aarch64 | arm64) echo aarch64-unknown-linux-musl ;;
        *) die "unsupported Linux arch: \$arch" ;;
      esac
      ;;
    Darwin)
      case "\$arch" in
        arm64 | aarch64) echo aarch64-apple-darwin ;;
        x86_64) echo x86_64-apple-darwin ;;
        *) die "unsupported macOS arch: \$arch" ;;
      esac
      ;;
    *)
      die "unsupported OS: \$os (need Linux or macOS)"
      ;;
  esac
}

workdir=\$(mktemp -d)
trap 'rm -rf "\$workdir"' EXIT

target=\$(detect_target)

if [ -n "\${CHARTER_VERSION:-}" ]; then
  # Accept both 1.2.0 and v1.2.0.
  version="\${CHARTER_VERSION#v}"
  tag="v\${version}"
  version_base="\${BASE_URL}/\${tag}/"
  archive="charter-\${version}-\${target}.tar.gz"
else
  need python3
  curl -fsSL "\${BASE_URL}/latest.json" -o "\$workdir/latest.json"
  eval "\$(
    CHARTER_TARGET="\$target" CHARTER_LATEST_JSON="\$workdir/latest.json" python3 <<'PY'
import json
import os
import shlex

with open(os.environ["CHARTER_LATEST_JSON"], encoding="utf-8") as f:
    data = json.load(f)
target = os.environ["CHARTER_TARGET"]
try:
    archive = data["assets"][target]
except KeyError as exc:
    raise SystemExit(f"latest.json has no asset for {target}") from exc
for key, value in (
    ("version", data["version"]),
    ("tag", data["tag"]),
    ("version_base", data["base_url"]),
    ("archive", archive),
):
    print(f"{key}={shlex.quote(value)}")
PY
  )"
  [ -n "\${version:-}" ] && [ -n "\${tag:-}" ] && [ -n "\${version_base:-}" ] && [ -n "\${archive:-}" ] \\
    || die "could not parse \${BASE_URL}/latest.json"
fi

echo "charter-install: \${tag} (\${target})"
curl -fsSL "\${version_base}\${archive}" -o "\$workdir/\${archive}"
curl -fsSL "\${version_base}SHA256SUMS" -o "\$workdir/SHA256SUMS"

expected=\$(awk -v f="\$archive" '\$2 == f || \$2 == ("*" f) || \$2 == ("./" f) { print \$1; exit }' "\$workdir/SHA256SUMS")
[ -n "\$expected" ] || die "SHA256SUMS has no entry for \${archive}"
actual=\$(sha256_file "\$workdir/\${archive}")
[ "\$expected" = "\$actual" ] || die "checksum mismatch for \${archive}"

tar -xzf "\$workdir/\${archive}" -C "\$workdir"
bin=\$(find "\$workdir" -type f -name charter | head -n 1)
[ -n "\$bin" ] || die "archive did not contain a charter binary"
chmod +x "\$bin"

mkdir -p "\$INSTALL_DIR"
cp "\$bin" "\${INSTALL_DIR}/charter"
case "\$version" in
  *-*) stage=" prerelease" ;;
  *) stage="" ;;
esac
echo "charter-install: installed \${INSTALL_DIR}/charter (\${version}\${stage})"
case ":\${PATH}:" in
  *":\${INSTALL_DIR}:"*) ;;
  *)
    echo "charter-install: add \${INSTALL_DIR} to PATH to run \\\`charter\\\`" >&2
    ;;
esac
`;

function assertSafeBaseUrl(baseUrl: string): string {
  const trimmed = baseUrl.trim();
  // Only allow a simple https origin so substitution cannot break the shell.
  if (!/^https:\/\/[a-z0-9.-]+$/i.test(trimmed)) {
    throw new Error(`invalid DOWNLOADS_BASE_URL: ${baseUrl}`);
  }
  return trimmed;
}

/** Shell installer text. `baseUrl` is the default CDN (overridable via CHARTER_BASE_URL). */
export function installShScript(
  baseUrl: string = DOWNLOADS_BASE_URL,
): string {
  const safe = assertSafeBaseUrl(baseUrl);
  return INSTALL_SH_TEMPLATE.replaceAll(BASE_URL_PLACEHOLDER, safe);
}
