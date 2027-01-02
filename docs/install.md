Use the install script, Homebrew, or the container image.

## Install

The script checks the download against `SHA256SUMS` for that release.

```install
```

Homebrew:

```sh
brew install chartermcp/charter/charter
```

If you installed the old cask, run `brew uninstall --cask charter` first.

Container:

```sh
docker pull ghcr.io/chartermcp/charter:1.0.0-rc.2
```

## Pin a version

The install script uses the latest GitHub Release, including a prerelease. Pin a version with `CHARTER_VERSION`:

```sh
CHARTER_VERSION=1.0.0-rc.2 curl -fsSL https://chartermcp.com/install | sh
```

## Platforms

- Linux x86_64 and aarch64, statically linked against musl
- macOS on Apple silicon

> [!INFO]
> There is no Intel Mac build, and no Windows build yet.

## Verify

Check the install with:

```sh
charter --version
```

For the container image:

```sh
docker run --rm ghcr.io/chartermcp/charter:1.0.0-rc.2 --version
```

Each GitHub Release includes the tarballs, `SHA256SUMS`, and `SHA256SUMS.sigstore.json`. After you download those files:

```sh
sha256sum --check --ignore-missing SHA256SUMS
cosign verify-blob SHA256SUMS --bundle SHA256SUMS.sigstore.json \
  --certificate-identity-regexp '^https://github.com/chartermcp/charter/\.github/workflows/release\.yml@' \
  --certificate-oidc-issuer https://token.actions.githubusercontent.com
```

On macOS, use `shasum -a 256 --check --ignore-missing SHA256SUMS`. The release notes repeat the cosign command with the GitHub Actions identity.

## Upgrade

Re-run the install script to replace a binary install. Homebrew and the container image upgrade with their own tools.

```sh
curl -fsSL https://chartermcp.com/install | sh
```

Homebrew:

```sh
brew upgrade charter
```

Container:

```sh
docker pull ghcr.io/chartermcp/charter:1.0.0-rc.2
```

## Next steps

- [Requirements](/docs/requirements)
- [Quickstart](/docs/quickstart)
