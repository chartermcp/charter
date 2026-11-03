# Contributing to Charter

Thanks for your interest in Charter. This document covers the two things you need
before opening a pull request: how to sign off your commits, and how to check your
work locally.

## Developer Certificate of Origin

Charter uses the [Developer Certificate of Origin](https://developercertificate.org/)
(DCO). There is no CLA to sign — instead, you certify that you wrote the contribution
or otherwise have the right to submit it under the project's license, by adding a
`Signed-off-by` line to each commit.

Git does this for you:

```sh
git commit -s                 # appends the trailer using your git user.name/user.email
git commit --amend -s         # add it to a commit that missed it
git rebase --signoff main     # add it to every commit on your branch
```

The trailer looks like this, and must match the author of the commit:

```
Signed-off-by: Jane Developer <jane@example.com>
```

CI rejects any pull request containing a commit without one. Use your real name; an
anonymous or pseudonymous sign-off does not satisfy the DCO.

### Developer Certificate of Origin 1.1

```
Developer Certificate of Origin
Version 1.1

Copyright (C) 2004, 2006 The Linux Foundation and its contributors.

Everyone is permitted to copy and distribute verbatim copies of this
license document, but changing it is not allowed.


Developer's Certificate of Origin 1.1

By making a contribution to this project, I certify that:

(a) The contribution was created in whole or in part by me and I
    have the right to submit it under the open source license
    indicated in the file; or

(b) The contribution is based upon previous work that, to the best
    of my knowledge, is covered under an appropriate open source
    license and I have the right under that license to submit that
    work with modifications, whether created in whole or in part
    by me, under the same license (unless I am permitted to submit
    under a different license), as indicated in the file; or

(c) The contribution was provided directly to me by some other
    person who certified (a), (b) or (c) and I have not modified
    it.

(d) I understand and agree that this project and the contribution
    are public and that a record of the contribution (including all
    personal information I submit with it, including my sign-off) is
    maintained indefinitely and may be redistributed consistent with
    this project or the open source license(s) involved.
```

## Building and testing

Charter is a Cargo workspace. You need a recent stable Rust toolchain (see
`rust-toolchain.toml`), [just](https://github.com/casey/just), and
[cargo-nextest](https://nexte.st/) (`cargo install cargo-nextest`). Some
crate-local tests use Postgres (`TEST_DATABASE_URL` or Docker/testcontainers).

Run the same gate CI runs:

```sh
just ok          # lint + test (what every PR must pass)
```

The pieces, if you want them separately:

```sh
just build       # fast local binary (target/fast/charter)
just build-release  # size-optimized binary, same profile CI ships
just lint        # cargo fmt --all --check + clippy (default and pro)
just test        # cargo nextest (default and pro feature sets)
```

`cargo test` without nextest is not what CI runs. Prefer `just test` / `just ok`.

On every pull request, GitHub Actions runs `just lint` and `just test` as
parallel jobs, then a `just ci` umbrella check that requires both. Locally,
`just ci` still runs them in sequence; `just ok` runs them in parallel.

## Code conventions

The full set lives in [CLAUDE.md](CLAUDE.md). The ones worth knowing up front:

- No `unsafe`. It is denied workspace-wide.
- No `.unwrap()` or `.expect()` outside test code. Propagate with `?`.
- Prefer exhaustive `match` over a `_` fallback where explicit handling is safer.
- Comments explain **why**, not what, and are usually unnecessary. Public items get a
  one-line `///` doc; private items get a comment only when the logic is genuinely
  non-obvious.
- Prefer tests that exercise public behavior. The former HTTP/Postgres suite is
  documented in [docs/integration-tests.md](docs/integration-tests.md); crate
  unit tests and `crates/*/tests/` are what CI runs.
- Planes, bounded contexts, and where DDD does/doesn't apply:
  [docs/architecture.md](docs/architecture.md).

## Reporting bugs and requesting features

Open an issue. For a bug, include what you expected, what happened, and the smallest
set of steps that reproduces it. If it involves a resource schema, the relevant part
of your config file is usually the fastest way to explain the setup.

## License

By contributing, you agree that your contributions will be licensed under the
[Apache License 2.0](LICENSE), the same license that covers the project.
