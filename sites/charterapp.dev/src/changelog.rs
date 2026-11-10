//! Changelog page, driven by the repo-root `CHANGELOG.md`.

use crate::docs::article::inline_view;
use crate::docs::md::inlines;
use std::sync::OnceLock;
use topcoat::{
    Result,
    context::Cx,
    router::page,
    view::{View, component, view},
};

/// Embedded Keep a Changelog file.
///
/// Sourced from the monorepo-root `CHANGELOG.md` via `build.rs` (local/CI
/// checkout) or `scripts/sync-changelog.sh` (Docker/Wrangler context).
const CHANGELOG_MD: &str = include_str!("../content/CHANGELOG.md");

#[derive(Debug)]
struct Release {
    version: String,
    date: String,
    summary: String,
    sections: Vec<Section>,
}

/// One Keep a Changelog group: Added, Changed, Deprecated, Removed, Fixed or
/// Security.
#[derive(Debug)]
struct Section {
    title: String,
    items: Vec<String>,
}

fn releases() -> &'static [Release] {
    static RELEASES: OnceLock<Vec<Release>> = OnceLock::new();
    RELEASES
        .get_or_init(|| parse_changelog(CHANGELOG_MD))
        .as_slice()
}

/// Parse Keep a Changelog markdown into newest-first released sections.
///
/// Skips `## [Unreleased]`. A version heading is `## [X.Y.Z] - YYYY-MM-DD`.
/// Soft-wrapped bullet and summary lines are joined with spaces.
fn parse_changelog(src: &str) -> Vec<Release> {
    let mut releases = Vec::new();
    let mut lines = src.lines().peekable();

    while let Some(line) = lines.next() {
        let Some((version, date)) = parse_version_heading(line) else {
            continue;
        };
        if version.eq_ignore_ascii_case("unreleased") {
            // Skip until the next version heading; leave that line for the loop.
            while let Some(next) = lines.peek() {
                if parse_version_heading(next).is_some() {
                    break;
                }
                lines.next();
            }
            continue;
        }

        let mut summary_parts: Vec<String> = Vec::new();
        let mut sections: Vec<Section> = Vec::new();
        let mut current_section: Option<Section> = None;
        let mut current_item: Option<String> = None;

        while let Some(next) = lines.peek().copied() {
            if parse_version_heading(next).is_some() {
                break;
            }
            let line = lines.next().expect("peeked line");

            if let Some(title) = line.strip_prefix("### ") {
                flush_item(&mut current_section, &mut current_item);
                if let Some(section) = current_section.take() {
                    if !section.items.is_empty() {
                        sections.push(section);
                    }
                }
                current_section = Some(Section {
                    title: title.trim().to_owned(),
                    items: Vec::new(),
                });
                continue;
            }

            if let Some(item) = line.strip_prefix("- ") {
                flush_item(&mut current_section, &mut current_item);
                current_item = Some(item.trim().to_owned());
                continue;
            }

            if is_soft_wrap_continuation(line) {
                if let Some(item) = current_item.as_mut() {
                    let piece = line.trim();
                    if !piece.is_empty() {
                        item.push(' ');
                        item.push_str(piece);
                    }
                    continue;
                }
            }

            if current_section.is_none() && current_item.is_none() {
                let trimmed = line.trim();
                if !trimmed.is_empty() {
                    summary_parts.push(trimmed.to_owned());
                }
            }
        }

        flush_item(&mut current_section, &mut current_item);
        if let Some(section) = current_section.take() {
            if !section.items.is_empty() {
                sections.push(section);
            }
        }

        releases.push(Release {
            version,
            date,
            summary: summary_parts.join(" "),
            sections,
        });
    }

    releases
}

fn parse_version_heading(line: &str) -> Option<(String, String)> {
    let rest = line.strip_prefix("## [")?;
    let (version, after_version) = rest.split_once(']')?;
    let date = after_version
        .trim()
        .strip_prefix('-')
        .map(str::trim)
        .unwrap_or("")
        .to_owned();
    Some((version.to_owned(), date))
}

fn is_soft_wrap_continuation(line: &str) -> bool {
    !line.is_empty()
        && line.starts_with(' ')
        && !line.trim_start().starts_with("- ")
        && !line.starts_with('#')
}

fn flush_item(section: &mut Option<Section>, item: &mut Option<String>) {
    if let (Some(section), Some(text)) = (section.as_mut(), item.take()) {
        section.items.push(text);
    }
}

#[page("/changelog/")]
pub async fn page(cx: &Cx) -> Result<impl View> {
    let (latest, previous) = releases()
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
async fn release_entry(cx: &Cx, release: &'static Release) -> Result<impl View> {
    Ok(view! {
        <div class="release">
            <h2 class="release-version">(format!("[{}] - {}", release.version, release.date))</h2>
            if !release.summary.is_empty() {
                <p>inline_view(runs: inlines(&release.summary))</p>
            }
            for section in &release.sections {
                <h3 class="release-subhead">(section.title.clone())</h3>
                <ul class="release-features">
                    for item in &section.items {
                        <li>inline_view(runs: inlines(item))</li>
                    }
                </ul>
            }
        </div>
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::site::{CHARTER_RELEASE, CHARTER_RELEASE_DATE};

    #[test]
    fn embedded_changelog_matches_site_release_constants() {
        let releases = parse_changelog(CHANGELOG_MD);
        assert!(
            !releases.is_empty(),
            "CHANGELOG.md must contain at least one released version"
        );
        assert!(
            releases
                .iter()
                .all(|r| !r.version.eq_ignore_ascii_case("unreleased")),
            "Unreleased must not appear on the site"
        );

        let latest = &releases[0];
        assert_eq!(
            latest.version, CHARTER_RELEASE,
            "bump CHARTER_RELEASE in site.rs when cutting a release"
        );
        assert_eq!(
            latest.date, CHARTER_RELEASE_DATE,
            "bump CHARTER_RELEASE_DATE in site.rs when cutting a release"
        );
        assert!(
            latest
                .sections
                .iter()
                .any(|section| !section.items.is_empty()),
            "latest release must have at least one non-empty section"
        );
    }

    #[test]
    fn skips_unreleased_and_keeps_order() {
        let src = "\
# Changelog

## [Unreleased]

- Added something unreleased.

## [1.2.0] - 2026-11-01

Summary for 1.2.

### Added

- Added support for widgets.
  Soft wrapped.

## [1.1.0] - 2026-10-01

### Fixed

- Fixed a bug where widgets weren’t loading.
";
        let releases = parse_changelog(src);
        assert_eq!(releases.len(), 2);
        assert_eq!(releases[0].version, "1.2.0");
        assert_eq!(releases[0].date, "2026-11-01");
        assert_eq!(releases[0].summary, "Summary for 1.2.");
        assert_eq!(
            releases[0].sections[0].items[0],
            "Added support for widgets. Soft wrapped."
        );
        assert_eq!(releases[1].version, "1.1.0");
        assert_eq!(
            releases[1].sections[0].items[0],
            "Fixed a bug where widgets weren’t loading."
        );
    }
}
