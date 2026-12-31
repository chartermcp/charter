# Release

CI runs on GitHub Actions for pull requests and pushes to `develop`. The Rust lint job runs `cargo fmt --check` and `cargo clippy`. The Rust e2e tests job runs `cargo test --test e2e`, and the Rust checks job runs every other `cargo test` target, including doctests. A separate Console e2e tests job installs Chromium and runs `npm run test:e2e:console` against Postgres. CircleCI config stays in the repo. Its workflows are turned off.

To cut a release, bump `Cargo.toml` and `CHANGELOG.md`, then publish a `vX.Y.Z` GitHub Release whose tag matches `Cargo.toml`. Mark alpha, beta, and rc releases as pre-releases.

Publishing the release starts the GitHub Actions Release workflow. It builds Linux musl and Apple silicon macOS binaries, then waits for required reviewers on the `release` environment. After approval, it attaches the tarballs, `SHA256SUMS`, and the cosign bundle to the release, publishes `ghcr.io/chartermcp/charter`, and updates the Homebrew cask. Confirm the GitHub Release assets, the GHCR image, and the Homebrew cask when the workflow finishes.

Keep immutable releases off. GitHub locks assets at publish time, and the Release workflow attaches the binaries after publish. The tagged commit needs a successful GitHub Actions CI push run on `develop`. If a publish fails, run the Release workflow from `develop` with `workflow_dispatch` and the existing tag, for example `v1.0.0-rc.1`. The workflow checks out that tag. A retry replaces assets already on the release.

Release jobs need `HOMEBREW_TAP_GITHUB_TOKEN`. Enable GitHub Actions, keep immutable releases off, and put required reviewers on the `release` environment.
