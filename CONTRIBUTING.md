# Contributing

Open pull requests against `develop`. GitHub Actions runs CI on the pull request. The change is ready when those checks pass.

Building and testing this repository needs Rust 1.99 or newer. A release binary runs without Rust. The server is a [Laravel for Rust](https://laravel.com/rust) application. Framework docs are at [laravel.com/rust/docs](https://laravel.com/rust/docs). Use those docs for the installed `laravel-rust` version.

## Setup

Rust changes need Postgres at `DATABASE_URL`. The `DATABASE_URL` user must be allowed to `CREATE DATABASE`, because each e2e test creates its own database.

Frontend changes also need Node.js 24. Other versions accepted by the `engines` field in `package.json` work too.

Copy `.env.example` to `.env` when you run the app locally. `charter new` can write Compose Postgres and start it.

The repo also has a Dev Container in `.devcontainer/`. Reopen the folder in the container to get Rust, Node.js 24, and Postgres 17. The create script copies `.env.example` when `.env` is missing, then runs `npm ci` and `cargo fetch`. Charter is on port 8000. Vite is on port 5173.

## Checks

Run the same commands CI runs for the files you changed.

Rust:

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

Frontend:

```sh
npm ci
npm run types:check
npm run check
npm run build
```

End-to-end tests live in `tests/e2e` and run as part of `cargo test`. Filter them with `cargo test --test e2e`.

Console browser tests live in `tests/e2e/console` and use Playwright. They need Postgres, a built frontend, and Chromium:

```sh
npx playwright install chromium
npm run test:e2e:console
```

That script builds assets, compiles `charter`, then runs the browser suite. Filter with `npx playwright test --config tests/e2e/console/playwright.config.ts -g 'guest'`.

## What to include

Match the files already next to the change. Keep handlers resource-oriented. Put a model's factory and policy in the same file as the model.

Add or update tests for the behavior you changed. Write HTTP feature tests and use the existing fakes. Follow `tests/console/resources/create.rs` for the test shape.

Update `docs/` when the change is visible to someone installing or running Charter. Add a note under Unreleased in `CHANGELOG.md` for a user-facing change.

Write a new forward migration when the schema needs to change. Leave a migration alone after it has run in a shared database.

Maintainers cut releases from [RELEASE.md](RELEASE.md).
