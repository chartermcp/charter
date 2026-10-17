use super::md::{Block, DocFile, Inline};
use super::nav::{self, NAV};
use crate::meta::docs_slug;
use topcoat::{
    Result,
    context::Cx,
    router::{Slot, layout, request::uri},
    view::{View, component, view},
};

// No trailing slash: Topcoat Path::starts_with treats `/docs/` as exact-only,
// so `/docs/quickstart/` would not inherit the sidebar shell.
#[layout("/docs")]
pub async fn docs_layout(cx: &Cx, slot: Slot<'_>) -> Result<impl View> {
    let path = uri(cx).path().to_string();
    let current = docs_slug(&path).unwrap_or("why-charter");
    Ok(view! {
        <div class="wrap docs-layout">
            docs_sidebar(current: current)
            (slot)
        </div>
    })
}

#[component]
async fn docs_sidebar(current: &str) -> Result<impl View> {
    let current_label = nav::label_for_slug(current);
    Ok(view! {
        <nav class="docs-nav" aria-label="Docs">
            <details class="docs-nav-menu">
                <summary class="docs-nav-toggle">
                    <span class="docs-nav-toggle-label">
                        <span class="docs-nav-toggle-kicker">"Docs"</span>
                        <span class="docs-nav-toggle-current">(current_label)</span>
                    </span>
                    <span class="docs-nav-toggle-chevron" aria-hidden="true"></span>
                </summary>
                <div class="docs-nav-groups">
                    for group in NAV {
                        <div class="group">
                            if let Some(label) = group.label {
                                <span class="group-label">(label)</span>
                            }
                            <ul>
                                for link in group.links {
                                    <li>
                                        <a
                                            href=(link.href)
                                            if link.slug == current { aria-current="page" }
                                        >(link.label)</a>
                                    </li>
                                }
                            </ul>
                        </div>
                    }
                </div>
            </details>
        </nav>
    })
}

#[component]
pub async fn article_from_doc(doc: DocFile) -> Result<impl View> {
    let has_questions = !doc.open_questions.is_empty();
    let has_next = doc.next_href.is_some() && doc.next_title.is_some();
    let next_href = doc.next_href.clone().unwrap_or_default();
    let next_title = doc.next_title.clone().unwrap_or_default();

    Ok(view! {
        <article class="article">
            <span class="eyebrow">(doc.eyebrow.as_str())</span>
            <h1>(doc.title.as_str())</h1>
            <p class="lead">(doc.lead.as_str())</p>

            if doc.draft {
                <p class="draft-note">"Draft. Technical details on this page are not final."</p>
            }

            if has_questions {
                <section>
                    <h2>"Open questions"</h2>
                    <ul>
                        for q in doc.open_questions {
                            <li>(q)</li>
                        }
                    </ul>
                </section>
            }

            for section in doc.sections {
                section_view(section: section)
            }

            if has_next {
                <a href=(next_href.as_str()) class="next">
                    <span>
                        <span class="kicker">"Next"</span>
                        <span class="title">(next_title.as_str())</span>
                    </span>
                    <span class="arrow" aria-hidden="true">"→"</span>
                </a>
            }
        </article>
    })
}

#[component]
async fn section_view(section: super::md::Section) -> Result<impl View> {
    Ok(view! {
        <section>
            <h2>(section.title.as_str())</h2>
            for block in section.blocks {
                block_view(block: block)
            }
        </section>
    })
}

#[component]
async fn block_view(block: Block) -> Result<impl View> {
    Ok(view! {
        match block {
            Block::Paragraph(text) => {
                <p>inline_view(runs: text)</p>
            }
            Block::List(items) => {
                <ul>
                    for item in items {
                        <li>inline_view(runs: item)</li>
                    }
                </ul>
            }
            Block::Code(code) => {
                <pre class="doc-code" tabindex="0"><code>(code)</code></pre>
            }
            Block::Cards(cards) => {
                <div class="standards">
                    for (label, text) in cards {
                        <div class="standard">
                            <span class="label">(label)</span>
                            <p>(text)</p>
                        </div>
                    }
                </div>
            }
        }
    })
}

/// Paragraph text with `backticked` spans rendered as `<code>`.
#[component]
pub(crate) async fn inline_view(runs: Vec<Inline>) -> Result<impl View> {
    Ok(view! {
        for run in runs {
            match run {
                Inline::Text(text) => { (text) }
                Inline::Code(code) => { <code>(code)</code> }
            }
        }
    })
}
