---
eyebrow: Get started
title: Install
lead: Charter is one static binary for Linux and macOS.
description: Install Charter.
next_href: /docs/quickstart/
next_title: Quickstart
---

## Install script

The script picks the build for your platform, checks it against the release's `SHA256SUMS` and installs it to `~/.local/bin`.

```sh
curl -fsSL https://charterapp.dev/install.sh | sh
```

Pin a version with `CHARTER_VERSION`, or change the target directory with `CHARTER_INSTALL_DIR`.

```sh
curl -fsSL https://charterapp.dev/install.sh | CHARTER_VERSION=1.0.0-alpha.1 sh
```

## Homebrew

```sh
brew install --cask snaapi/charter/charter
```

## Container image

Prereleases are published under their exact version. `latest` only moves for stable releases.

```sh
docker pull ghcr.io/snaapi/charter:1.0.0-alpha.1
```

## Platforms

- Linux x86_64 and aarch64, statically linked against musl
- macOS Apple silicon and Intel

> [!INFO]
> There is no Windows build yet.

## Verify

Each release's tarballs and `SHA256SUMS` are published at `https://downloads.charterapp.dev/v<version>/`, and the install script checks the download against them. Check the install with:

```sh
charter --version
```

## Alpha status

> [!WARNING]
> 1.0.0-alpha.1 is the first public alpha. The config format, the REST and MCP surfaces and the CLI may still change before 1.0.0.
