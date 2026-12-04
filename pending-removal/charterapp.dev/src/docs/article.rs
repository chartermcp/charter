use super::highlight::{self, Token};
use super::md::{Block, DocFile, Inline, Level, ListItem, ListKind, Note, NoteBlock, Tone};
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
async fn docs_sidebar(cx: &Cx, current: &str) -> Result<impl View> {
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
pub async fn article_from_doc(cx: &Cx, doc: DocFile) -> Result<impl View> {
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
                note_view(note: draft_note())
            }

            if has_questions {
                <section>
                    section_heading(id: "open-questions", title: "Open questions")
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
async fn section_view(cx: &Cx, section: super::md::Section) -> Result<impl View> {
    Ok(view! {
        <section>
            section_heading(id: section.id.as_str(), title: section.title.as_str())
            for block in section.blocks {
                block_view(block: block)
            }
        </section>
    })
}

#[component]
async fn block_view(cx: &Cx, block: Block) -> Result<impl View> {
    Ok(view! {
        match block {
            Block::Heading { level, text, id } => {
                heading_view(level: level, runs: text, id: id)
            }
            Block::Paragraph(text) => {
                <p>inline_view(runs: text)</p>
            }
            Block::List(kind, items) => {
                list_view(kind: kind, items: items)
            }
            Block::Table { headers, rows } => {
                table_view(headers: headers, rows: rows)
            }
            Block::Code { lang, code } => {
                code_view(lang: lang, code: code)
            }
            Block::Note(note) => {
                note_view(note: note)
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

fn draft_note() -> Note {
    Note {
        tone: Tone::Warning,
        collapsed: false,
        blocks: vec![NoteBlock::Paragraph(vec![Inline::Text(
            "Draft. Technical details on this page are not final.".to_owned(),
        )])],
    }
}

/// A `<details>` callout; the icon comes from CSS so each tone's class picks it.
#[component]
async fn note_view(cx: &Cx, note: Note) -> Result<impl View> {
    let (class, label) = match note.tone {
        Tone::Info => ("note note-info", "Info"),
        Tone::Warning => ("note note-warning", "Warning"),
        Tone::Danger => ("note note-danger", "Danger"),
    };
    let open = !note.collapsed;
    Ok(view! {
        <details class=(class) if open { open="" }>
            <summary class="note-summary">
                <span class="note-icon" aria-hidden="true"></span>
                <span class="note-label">(label)</span>
                <span class="note-chevron" aria-hidden="true"></span>
            </summary>
            <div class="note-body">
                for block in note.blocks {
                    match block {
                        NoteBlock::Paragraph(runs) => {
                            <p>inline_view(runs: runs)</p>
                        }
                        NoteBlock::List(items) => {
                            <ul>
                                for item in items {
                                    list_item_view(item: item)
                                }
                            </ul>
                        }
                    }
                }
            </div>
        </details>
    })
}

/// Section `h2` with a fragment id and hover `#` permalink.
#[component]
pub(crate) async fn section_heading(cx: &Cx, id: &str, title: &str) -> Result<impl View> {
    let href = format!("#{id}");
    Ok(view! {
        <h2 id=(id)>
            (title)
            <a class="heading-anchor" href=(href.as_str()) aria-label="Link to this section">"#"</a>
        </h2>
    })
}

#[component]
async fn heading_view(cx: &Cx, level: Level, runs: Vec<Inline>, id: String) -> Result<impl View> {
    let href = format!("#{id}");
    Ok(view! {
        match level {
            Level::H3 => {
                <h3 id=(id.as_str())>
                    inline_view(runs: runs)
                    <a class="heading-anchor" href=(href.as_str()) aria-label="Link to this section">"#"</a>
                </h3>
            }
            Level::H4 => {
                <h4 id=(id.as_str())>
                    inline_view(runs: runs)
                    <a class="heading-anchor" href=(href.as_str()) aria-label="Link to this section">"#"</a>
                </h4>
            }
            Level::H5 => {
                <h5 id=(id.as_str())>
                    inline_view(runs: runs)
                    <a class="heading-anchor" href=(href.as_str()) aria-label="Link to this section">"#"</a>
                </h5>
            }
            Level::H6 => {
                <h6 id=(id.as_str())>
                    inline_view(runs: runs)
                    <a class="heading-anchor" href=(href.as_str()) aria-label="Link to this section">"#"</a>
                </h6>
            }
        }
    })
}

#[component]
async fn list_view(cx: &Cx, kind: ListKind, items: Vec<ListItem>) -> Result<impl View> {
    Ok(view! {
        match kind {
            ListKind::Unordered => {
                <ul>
                    for item in items {
                        list_item_view(item: item)
                    }
                </ul>
            }
            ListKind::Ordered => {
                <ol>
                    for item in items {
                        list_item_view(item: item)
                    }
                </ol>
            }
        }
    })
}

#[component]
async fn list_item_view(cx: &Cx, item: ListItem) -> Result<impl View> {
    let has_children = !item.children.is_empty();
    Ok(view! {
        <li>
            inline_view(runs: item.text)
            if has_children {
                <ul>
                    for child in item.children {
                        <li>inline_view(runs: child)</li>
                    }
                </ul>
            }
        </li>
    })
}

#[component]
async fn table_view(
    cx: &Cx,
    headers: Vec<Vec<Inline>>,
    rows: Vec<Vec<Vec<Inline>>>,
) -> Result<impl View> {
    Ok(view! {
        <div class="doc-table-wrap">
            <table>
                <thead>
                    <tr>
                        for cell in headers {
                            <th>inline_view(runs: cell)</th>
                        }
                    </tr>
                </thead>
                <tbody>
                    for row in rows {
                        <tr>
                            for cell in row {
                                <td>inline_view(runs: cell)</td>
                            }
                        </tr>
                    }
                </tbody>
            </table>
        </div>
    })
}

/// Fenced code with optional syntect highlighting.
#[component]
async fn code_view(cx: &Cx, lang: Option<String>, code: String) -> Result<impl View> {
    let tokens = highlight::tokens(lang.as_deref(), &code);
    Ok(view! {
        <pre class="doc-code" tabindex="0"><code>
            highlighted_tokens(tokens: tokens)
        </code></pre>
    })
}

#[component]
async fn highlighted_tokens(cx: &Cx, tokens: Vec<Token>) -> Result<impl View> {
    Ok(view! {
        for token in tokens {
            match token.class {
                Some(class) => { <span class=(class)>(token.text)</span> }
                None => { (token.text) }
            }
        }
    })
}

/// Paragraph text with `backticked` spans as `<code>`, `**bold**` as
/// `<strong>`, `*italic*` as `<em>`, and `[label](href)` as anchors.
#[component]
pub(crate) async fn inline_view(cx: &Cx, runs: Vec<Inline>) -> Result<impl View> {
    Ok(view! {
        for run in runs {
            match run {
                Inline::Text(text) => { (text) }
                Inline::Code(code) => { <code>(code)</code> }
                Inline::Strong(text) => { <strong>(text)</strong> }
                Inline::Emphasis(text) => { <em>(text)</em> }
                Inline::Link { text, href } => {
                    <a href=(href.as_str())>(text)</a>
                }
            }
        }
    })
}
