Use the install script, Homebrew, or the container image.

## Install

The script checks the download against `SHA256SUMS` for that release.

```install
```

Homebrew:

```sh
brew install --cask chartermcp/charter/charter
```

Container:

```sh
docker pull ghcr.io/chartermcp/charter:1.0.0-rc.1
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
docker run --rm ghcr.io/chartermcp/charter:1.0.0-rc.1 --version
```

## Upgrade

Re-run the install script to replace a binary install. Homebrew and the container image upgrade with their own tools.

```sh
curl -fsSL https://chartermcp.com/install.sh | sh
```

Homebrew:

```sh
brew upgrade --cask charter
```

Container:

```sh
docker pull ghcr.io/chartermcp/charter:1.0.0-rc.1
```

> [!WARNING]
> 1.0.0-rc.1 is a public release candidate. The config format, the REST and MCP surfaces, and the CLI may still change before 1.0.0.

## Next steps

- [Requirements](/docs/requirements)
- [Quickstart](/docs/quickstart)
