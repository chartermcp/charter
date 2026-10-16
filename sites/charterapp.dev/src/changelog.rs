use topcoat::{
    Result,
    router::page,
    view::{View, view},
};

/// Newest-first release notes. Until a real feed exists, show the empty state.
/// Each entry is: version, date, one-line summary (Intent-style release history).
#[page("/changelog/")]
pub async fn page() -> Result<impl View> {
    Ok(view! {
        <div class="wrap docs-layout">
            <nav class="docs-nav" aria-label="Changelog">
                <details class="docs-nav-menu">
                    <summary class="docs-nav-toggle">
                        <span class="docs-nav-toggle-label">
                            <span class="docs-nav-toggle-kicker">"Changelog"</span>
                            <span class="docs-nav-toggle-current">"Release History"</span>
                        </span>
                        <span class="docs-nav-toggle-chevron" aria-hidden="true"></span>
                    </summary>
                    <div class="docs-nav-groups">
                        <div class="group">
                            <span class="group-label">"Changelog"</span>
                            <ul>
                                <li>
                                    <a href="/changelog/#release-history" aria-current="page">
                                        "Release History"
                                    </a>
                                </li>
                            </ul>
                        </div>
                    </div>
                </details>
            </nav>
            <article class="article">
                <span class="eyebrow">"Changelog"</span>
                <h1>"Release History"</h1>
                <p class="lead">"Previous Charter releases and their notes."</p>

                <section id="release-history" class="release-history">
                    <p class="release-empty">"First release coming soon."</p>
                    // Example shape when entries land (newest first):
                    // <p class="release-meta">"v0.1.0 (October 12, 2026)"</p>
                    // <p>"One-line summary of the release."</p>
                </section>
            </article>
        </div>
    })
}
