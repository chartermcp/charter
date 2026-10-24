use crate::docs::article::inline_view;
use crate::docs::md::inlines;
use crate::site::{CHARTER_RELEASE, CHARTER_RELEASE_DATE};
use topcoat::{
    Result,
    router::page,
    view::{View, component, view},
};

struct Release {
    version: &'static str,
    date: &'static str,
    summary: &'static str,
    sections: &'static [Section],
}

/// One Keep a Changelog group: Added, Changed, Deprecated, Removed, Fixed or
/// Security.
struct Section {
    title: &'static str,
    items: &'static [&'static str],
}

/// Newest first, kept in step with the root `CHANGELOG.md`.
const RELEASES: &[Release] = &[Release {
    version: CHARTER_RELEASE,
    date: CHARTER_RELEASE_DATE,
    summary: "The first public alpha of Charter 1.0, and the first release with a changelog, so this entry lists everything in it. Describe your API once in a YAML or TOML file and one binary serves it to agents, apps, and the command line. The config format, the REST and MCP surfaces, and the CLI may still change before 1.0.0. Release binaries don’t include the admin console, and there is no Windows build yet.",
    sections: &[
        Section {
            title: "Added",
            items: &[
                "Added support for serving every interface from one config file: MCP, a JSON:API REST API under `/v1`, OpenAPI at `/openapi.json` and `/openapi.yaml`, and reference docs at `/docs` and `/llms.txt`.",
                "Added a built-in MCP server with 21 tools for shaping resources, fields, permissions, and webhooks and reading records, over stdio (`charter mcp`) or HTTP (`/mcp`). Tool calls act as the role set in `CHARTER_MCP_ROLE`.",
                "Added role-based permissions per action, with field-level and row-level rules and server-filled fields such as `owner_id`.",
                "Added email/password and Google/GitHub sign-in, hashed API keys with optional expiry, and short-lived access tokens (PASETO v4.local) that are revoked when a user’s token version changes.",
                "Added the `charter export` and `charter import config` commands. `charter import config` shows a dry run until `--apply` is passed.",
                "Added webhooks for record events, with before/after state, wildcard subscriptions, and retries with exponential backoff.",
                "Added CSV and Excel import that creates resources and fields from uploaded files and loads their rows.",
                "Added embedded SQLite by default, and Postgres support via `DATABASE_URL`.",
                "Added OpenTelemetry traces and metrics for requests and database queries.",
                "Added an optional TLS listener, with a separate plaintext port for health checks.",
                "Added an activity ledger that records schema, auth, and import changes.",
                "Added CLI commands for resources, fields, permissions, webhooks, users, roles, API keys, admins, and service accounts.",
                "Added binaries for Linux (x86_64, aarch64) and macOS (Apple silicon, Intel), installable with `curl -fsSL https://charterapp.dev/install.sh | sh` or the Homebrew cask.",
            ],
        },
        Section {
            title: "Changed",
            items: &[
                "`charter --help` now describes Charter as an open source API runtime.",
                "`charter dev` now prints the address it is bound to when `--host` is not loopback.",
                "`charter serve` now logs its version at startup.",
                "Requests to OAuth providers now send a `User-Agent` of `charter/<version>`.",
            ],
        },
    ],
}];

#[page("/changelog/")]
pub async fn page() -> Result<impl View> {
    let (latest, previous) = RELEASES
        .split_first()
        .map_or((None, &[][..]), |(l, p)| (Some(l), p));
    let has_previous = !previous.is_empty();
    Ok(view! {
        <div class="wrap docs-layout">
            <nav class="docs-nav" aria-label="Changelog">
                <details class="docs-nav-menu">
                    <summary class="docs-nav-toggle">
                        <span class="docs-nav-toggle-label">
                            <span class="docs-nav-toggle-kicker">"Changelog"</span>
                            <span class="docs-nav-toggle-current">"Latest Release"</span>
                        </span>
                        <span class="docs-nav-toggle-chevron" aria-hidden="true"></span>
                    </summary>
                    <div class="docs-nav-groups">
                        <div class="group">
                            <span class="group-label">"Changelog"</span>
                            <ul>
                                <li>
                                    <a href="/changelog/#latest-release" aria-current="page">
                                        "Latest Release"
                                    </a>
                                </li>
                                if has_previous {
                                    <li>
                                        <a href="/changelog/#previous-releases">"Previous Releases"</a>
                                    </li>
                                }
                            </ul>
                        </div>
                    </div>
                </details>
            </nav>
            <article class="article">
                <span class="eyebrow">"Changelog"</span>
                <h1>"Updates"</h1>
                <p class="lead">"New features and changes in each Charter release."</p>

                if let Some(release) = latest {
                    <section id="latest-release" class="release-history">
                        <span class="release-section">"Latest Release"</span>
                        release_entry(release: release)
                    </section>
                }

                if has_previous {
                    <section id="previous-releases" class="release-history">
                        <span class="release-section">"Previous Releases"</span>
                        for release in previous {
                            release_entry(release: release)
                        }
                    </section>
                }
            </article>
        </div>
    })
}

#[component]
async fn release_entry(release: &'static Release) -> Result<impl View> {
    Ok(view! {
        <div class="release">
            <h2 class="release-version">(format!("[{}] - {}", release.version, release.date))</h2>
            <p>inline_view(runs: inlines(release.summary))</p>
            for section in release.sections {
                <h3 class="release-subhead">(section.title)</h3>
                <ul class="release-features">
                    for item in section.items {
                        <li>inline_view(runs: inlines(item))</li>
                    }
                </ul>
            }
        </div>
    })
}
