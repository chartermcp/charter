//! Minimal markdown → article blocks for docs (no MDX runtime).

use std::collections::HashSet;

#[derive(Debug)]
pub struct DocFile {
    pub eyebrow: String,
    pub title: String,
    pub lead: String,
    #[allow(dead_code)]
    pub description: String,
    pub draft: bool,
    pub next_href: Option<String>,
    pub next_title: Option<String>,
    pub open_questions: Vec<String>,
    pub sections: Vec<Section>,
}

#[derive(Debug)]
pub struct Section {
    pub title: String,
    /// Stable fragment id for `#…` links (`slugify` of the title, uniquified).
    pub id: String,
    pub blocks: Vec<Block>,
}

#[derive(Debug)]
pub enum Block {
    Heading {
        level: Level,
        text: Vec<Inline>,
        id: String,
    },
    Paragraph(Vec<Inline>),
    List(ListKind, Vec<ListItem>),
    Table {
        headers: Vec<Vec<Inline>>,
        rows: Vec<Vec<Vec<Inline>>>,
    },
    Code {
        lang: Option<String>,
        code: String,
    },
    Cards(Vec<(String, String)>),
    Note(Note),
}

/// Bullet (`-`) or numbered (`1.`) list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListKind {
    Unordered,
    Ordered,
}

/// A callout from `> [!INFO]`, `> [!WARNING]` or `> [!DANGER]`. A trailing
/// `-`, as in `> [!INFO]-`, starts it collapsed.
#[derive(Debug)]
pub struct Note {
    pub tone: Tone,
    pub collapsed: bool,
    pub blocks: Vec<NoteBlock>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Info,
    Warning,
    Danger,
}

/// What a note can hold. Kept apart from [`Block`] so a note can't nest
/// another note, which the renderer couldn't express as a finite type.
#[derive(Debug)]
pub enum NoteBlock {
    Paragraph(Vec<Inline>),
    List(Vec<ListItem>),
}

/// Heading levels below a section's `##`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    H3,
    H4,
    H5,
    H6,
}

#[derive(Debug)]
pub struct ListItem {
    pub text: Vec<Inline>,
    /// Items indented under this one. Only one level of nesting is kept.
    pub children: Vec<Vec<Inline>>,
}

/// A run of paragraph text: plain, a `backticked` code span, `**bold**`,
/// `*italic*`, or a `[label](href)` link.
#[derive(Debug, PartialEq, Eq)]
pub enum Inline {
    Text(String),
    Code(String),
    Strong(String),
    Emphasis(String),
    Link { text: String, href: String },
}

/// Split on backticks, then on links and `**` outside code; unclosed markers
/// stay literal.
pub fn inlines(text: &str) -> Vec<Inline> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find('`') {
        let Some(len) = rest[start + 1..].find('`') else {
            break;
        };
        push_text(&mut out, &rest[..start]);
        out.push(Inline::Code(rest[start + 1..start + 1 + len].to_owned()));
        rest = &rest[start + 2 + len..];
    }
    push_text(&mut out, rest);
    out
}

fn push_text(out: &mut Vec<Inline>, text: &str) {
    let mut rest = text;
    while !rest.is_empty() {
        match next_link(rest) {
            Some((before, label, href, after)) => {
                push_strong(out, before);
                out.push(Inline::Link {
                    text: label.to_owned(),
                    href: href.to_owned(),
                });
                rest = after;
            }
            None => {
                push_strong(out, rest);
                break;
            }
        }
    }
}

/// Next `[label](href)` with a non-empty label and href and no whitespace in
/// the href. Returns text before the link, label, href, and the remainder.
fn next_link(text: &str) -> Option<(&str, &str, &str, &str)> {
    let mut search = text;
    let mut offset = 0;
    while let Some(rel) = search.find('[') {
        let start = offset + rel;
        let after_open = &text[start + 1..];
        let Some(mid) = after_open.find("](") else {
            offset = start + 1;
            search = &text[offset..];
            continue;
        };
        let label = &after_open[..mid];
        let after_mid = &after_open[mid + 2..];
        let Some(end) = after_mid.find(')') else {
            offset = start + 1;
            search = &text[offset..];
            continue;
        };
        let href = &after_mid[..end];
        if !label.is_empty()
            && !href.is_empty()
            && !href.chars().any(char::is_whitespace)
            && !label.contains('[')
        {
            return Some((&text[..start], label, href, &after_mid[end + 1..]));
        }
        offset = start + 1;
        search = &text[offset..];
    }
    None
}

fn push_strong(out: &mut Vec<Inline>, text: &str) {
    let mut rest = text;
    while let Some(start) = rest.find("**") {
        let Some(len) = rest[start + 2..].find("**").filter(|&len| len > 0) else {
            break;
        };
        if start > 0 {
            push_emphasis(out, &rest[..start]);
        }
        out.push(Inline::Strong(rest[start + 2..start + 2 + len].to_owned()));
        rest = &rest[start + 4 + len..];
    }
    if !rest.is_empty() {
        push_emphasis(out, rest);
    }
}

/// Single-asterisk emphasis. Skips `**` so bold stays with [`push_strong`].
fn push_emphasis(out: &mut Vec<Inline>, text: &str) {
    let mut rest = text;
    while let Some(start) = next_single_asterisk(rest) {
        let after = &rest[start + 1..];
        let Some(len) = closing_single_asterisk(after).filter(|&len| len > 0) else {
            break;
        };
        if start > 0 {
            out.push(Inline::Text(rest[..start].to_owned()));
        }
        out.push(Inline::Emphasis(after[..len].to_owned()));
        rest = &after[len + 1..];
    }
    if !rest.is_empty() {
        out.push(Inline::Text(rest.to_owned()));
    }
}

fn next_single_asterisk(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'*' {
            i += 1;
            continue;
        }
        if i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            i += 2;
            continue;
        }
        return Some(i);
    }
    None
}

fn closing_single_asterisk(after_open: &str) -> Option<usize> {
    let bytes = after_open.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'*' {
            i += 1;
            continue;
        }
        if i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            i += 2;
            continue;
        }
        return Some(i);
    }
    None
}

/// `### title` through `###### title`; `##` starts a section instead.
fn heading(line: &str) -> Option<(Level, &str)> {
    let hashes = line.bytes().take_while(|&b| b == b'#').count();
    let level = match hashes {
        3 => Level::H3,
        4 => Level::H4,
        5 => Level::H5,
        6 => Level::H6,
        _ => return None,
    };
    let text = line[hashes..].strip_prefix(' ')?;
    Some((level, text.trim()))
}

/// Visible text of inline runs, for heading slugs (code, links, emphasis included).
pub fn plain_text(runs: &[Inline]) -> String {
    let mut out = String::new();
    for run in runs {
        match run {
            Inline::Text(text)
            | Inline::Code(text)
            | Inline::Strong(text)
            | Inline::Emphasis(text) => out.push_str(text),
            Inline::Link { text, .. } => out.push_str(text),
        }
    }
    out
}

/// Lowercase ASCII slug: letters and digits kept, runs of space/`-`/`_` become
/// one hyphen, other punctuation dropped. Empty input becomes `section`.
pub fn slugify(text: &str) -> String {
    let mut out = String::new();
    let mut pending_hyphen = false;
    for c in text.chars() {
        if c.is_ascii_alphanumeric() {
            if pending_hyphen && !out.is_empty() {
                out.push('-');
            }
            pending_hyphen = false;
            out.push(c.to_ascii_lowercase());
        } else if c.is_whitespace() || c == '-' || c == '_' {
            pending_hyphen = true;
        }
    }
    if out.is_empty() {
        "section".to_owned()
    } else {
        out
    }
}

/// First free id for `slugify(text)`: bare, then `-1`, `-2`, … against `used`.
fn allocate_id(text: &str, used: &mut HashSet<String>) -> String {
    let base = slugify(text);
    let mut n = 0u32;
    loop {
        let id = if n == 0 {
            base.clone()
        } else {
            format!("{base}-{n}")
        };
        if used.insert(id.clone()) {
            return id;
        }
        n += 1;
    }
}

fn indent(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

fn unordered_item(line: &str) -> Option<&str> {
    line.trim().strip_prefix("- ")
}

/// `1. item` (one or more digits, then `. `).
fn ordered_item(line: &str) -> Option<&str> {
    let text = line.trim();
    let digits = text.bytes().take_while(u8::is_ascii_digit).count();
    if digits == 0 {
        return None;
    }
    text[digits..].strip_prefix(". ")
}

/// GFM-style table row: leading `|`, cells split on `|`.
fn table_row_cells(line: &str) -> Option<Vec<&str>> {
    let text = line.trim();
    if !text.starts_with('|') {
        return None;
    }
    let inner = text.strip_prefix('|')?;
    let inner = inner.strip_suffix('|').unwrap_or(inner);
    Some(inner.split('|').map(str::trim).collect())
}

fn is_table_separator(cells: &[&str]) -> bool {
    !cells.is_empty()
        && cells.iter().all(|cell| {
            let cell = cell.trim().trim_matches(':');
            !cell.is_empty() && cell.chars().all(|ch| ch == '-')
        })
}

/// Appends an item, under the previous one when `nested`.
fn push_list_item(items: &mut Vec<ListItem>, text: &str, nested: bool) {
    let runs = inlines(text);
    match items.last_mut() {
        Some(parent) if nested => parent.children.push(runs),
        Some(_) | None => items.push(ListItem {
            text: runs,
            children: Vec::new(),
        }),
    }
}

/// Collect `-` or `1.` items starting at `first` / `line`, including nested
/// children with greater indent.
fn collect_list<'a>(
    lines: &mut std::iter::Peekable<impl Iterator<Item = &'a str>>,
    line: &str,
    first: &str,
    kind: ListKind,
) -> Vec<ListItem> {
    let base = indent(line);
    let mut items = Vec::new();
    push_list_item(&mut items, first, false);
    while let Some(next) = lines.peek().copied() {
        let nested = indent(next) > base;
        let item = match kind {
            ListKind::Unordered => unordered_item(next),
            ListKind::Ordered => ordered_item(next).or_else(|| {
                // Nested bullets under a numbered item.
                if nested { unordered_item(next) } else { None }
            }),
        };
        let Some(text) = item else {
            break;
        };
        push_list_item(&mut items, text, nested);
        lines.next();
    }
    items
}

/// `> [!WARNING]` and friends, in any case, with whether a trailing `-`
/// asks for the note to start collapsed.
fn note_start(line: &str) -> Option<(Tone, bool)> {
    let marker = line.strip_prefix('>')?.trim().strip_prefix("[!")?;
    let (name, collapsed) = match marker.strip_suffix("]-") {
        Some(name) => (name, true),
        None => (marker.strip_suffix(']')?, false),
    };
    let tone = match name.to_ascii_lowercase().as_str() {
        "info" => Tone::Info,
        "warning" => Tone::Warning,
        "danger" => Tone::Danger,
        _ => return None,
    };
    Some((tone, collapsed))
}

/// Paragraphs and lists from a note's lines, with the `>` already stripped.
fn note_blocks(lines: &[&str]) -> Vec<NoteBlock> {
    let mut blocks = Vec::new();
    let mut para: Vec<&str> = Vec::new();
    let mut items: Vec<ListItem> = Vec::new();
    for line in lines {
        let text = line.trim();
        if let Some(item) = unordered_item(line) {
            flush_paragraph(&mut blocks, &mut para);
            push_list_item(&mut items, item, indent(line) > 0);
            continue;
        }
        if !items.is_empty() {
            blocks.push(NoteBlock::List(std::mem::take(&mut items)));
        }
        if text.is_empty() {
            flush_paragraph(&mut blocks, &mut para);
        } else {
            para.push(text);
        }
    }
    flush_paragraph(&mut blocks, &mut para);
    if !items.is_empty() {
        blocks.push(NoteBlock::List(items));
    }
    blocks
}

fn flush_paragraph(blocks: &mut Vec<NoteBlock>, para: &mut Vec<&str>) {
    if !para.is_empty() {
        blocks.push(NoteBlock::Paragraph(inlines(&para.join(" "))));
        para.clear();
    }
}

pub fn parse(source: &str) -> DocFile {
    let (fm, body) = split_frontmatter(source);
    let mut doc = DocFile {
        eyebrow: fm.get("eyebrow").cloned().unwrap_or_default(),
        title: fm.get("title").cloned().unwrap_or_default(),
        lead: fm.get("lead").cloned().unwrap_or_default(),
        description: fm.get("description").cloned().unwrap_or_default(),
        draft: fm.get("draft").map(|v| v == "true").unwrap_or(false),
        next_href: fm.get("next_href").cloned(),
        next_title: fm.get("next_title").cloned(),
        open_questions: Vec::new(),
        sections: Vec::new(),
    };

    if let Some(raw) = fm.get("open_questions") {
        doc.open_questions = raw
            .split('|')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect();
    }

    let mut used_ids = HashSet::new();
    // Rendered before sections when present; reserve so a matching ## doesn't collide.
    if !doc.open_questions.is_empty() {
        used_ids.insert("open-questions".to_owned());
    }

    let mut current: Option<Section> = None;
    let mut lines = body.lines().peekable();

    while let Some(line) = lines.next() {
        if let Some(title) = line.strip_prefix("## ") {
            if let Some(section) = current.take() {
                doc.sections.push(section);
            }
            let title = title.trim().to_owned();
            let id = allocate_id(&title, &mut used_ids);
            current = Some(Section {
                title,
                id,
                blocks: Vec::new(),
            });
            continue;
        }

        if line.trim() == "```cards" {
            let mut cards = Vec::new();
            for card_line in lines.by_ref() {
                if card_line.trim() == "```" {
                    break;
                }
                if let Some((label, text)) = card_line.split_once('|') {
                    cards.push((label.trim().to_owned(), text.trim().to_owned()));
                }
            }
            if let Some(section) = current.as_mut() {
                section.blocks.push(Block::Cards(cards));
            }
            continue;
        }

        if let Some(info) = line.trim().strip_prefix("```") {
            let lang = fence_lang(info);
            let mut code = Vec::new();
            for code_line in lines.by_ref() {
                if code_line.trim() == "```" {
                    break;
                }
                code.push(code_line);
            }
            if let Some(section) = current.as_mut() {
                section.blocks.push(Block::Code {
                    lang,
                    code: code.join("\n"),
                });
            }
            continue;
        }

        if line.trim().is_empty() {
            continue;
        }

        if let Some((level, title)) = heading(line.trim()) {
            if let Some(section) = current.as_mut() {
                let text = inlines(title);
                let id = allocate_id(&plain_text(&text), &mut used_ids);
                section.blocks.push(Block::Heading { level, text, id });
            }
            continue;
        }

        if let Some((tone, collapsed)) = note_start(line.trim()) {
            let mut body = Vec::new();
            while let Some(next) = lines.peek().copied() {
                let Some(inner) = next.trim_start().strip_prefix('>') else {
                    break;
                };
                body.push(inner.strip_prefix(' ').unwrap_or(inner));
                lines.next();
            }
            if let Some(section) = current.as_mut() {
                section.blocks.push(Block::Note(Note {
                    tone,
                    collapsed,
                    blocks: note_blocks(&body),
                }));
            }
            continue;
        }

        if let Some(first) = unordered_item(line) {
            let items = collect_list(&mut lines, line, first, ListKind::Unordered);
            if let Some(section) = current.as_mut() {
                section.blocks.push(Block::List(ListKind::Unordered, items));
            }
            continue;
        }

        if let Some(first) = ordered_item(line) {
            let items = collect_list(&mut lines, line, first, ListKind::Ordered);
            if let Some(section) = current.as_mut() {
                section.blocks.push(Block::List(ListKind::Ordered, items));
            }
            continue;
        }

        if let Some(header_cells) = table_row_cells(line) {
            let sep = lines.peek().copied().and_then(table_row_cells);
            if sep.as_ref().is_some_and(|cells| is_table_separator(cells)) {
                lines.next();
                let headers: Vec<Vec<Inline>> = header_cells.into_iter().map(inlines).collect();
                let mut rows = Vec::new();
                while let Some(next) = lines.peek().copied() {
                    let Some(cells) = table_row_cells(next) else {
                        break;
                    };
                    if is_table_separator(&cells) {
                        break;
                    }
                    lines.next();
                    rows.push(cells.into_iter().map(inlines).collect());
                }
                if let Some(section) = current.as_mut() {
                    section.blocks.push(Block::Table { headers, rows });
                }
                continue;
            }
        }

        // Collect paragraph until blank line or next heading / fence / list / table.
        let mut para = line.trim().to_owned();
        while let Some(next) = lines.peek() {
            let t = next.trim();
            if t.is_empty()
                || t.starts_with("## ")
                || t.starts_with("```")
                || unordered_item(t).is_some()
                || ordered_item(t).is_some()
                || table_row_cells(t).is_some()
                || heading(t).is_some()
                || note_start(t).is_some()
            {
                break;
            }
            para.push(' ');
            para.push_str(t);
            lines.next();
        }
        if let Some(section) = current.as_mut() {
            section.blocks.push(Block::Paragraph(inlines(&para)));
        }
    }

    if let Some(section) = current {
        doc.sections.push(section);
    }

    doc
}

/// First token of a fence info string (`sh`, `toml title=…` → `sh` / `toml`).
fn fence_lang(info: &str) -> Option<String> {
    let token = info.split_whitespace().next().unwrap_or("");
    if token.is_empty() {
        None
    } else {
        Some(token.to_ascii_lowercase())
    }
}

fn split_frontmatter(source: &str) -> (std::collections::HashMap<String, String>, &str) {
    let mut map = std::collections::HashMap::new();
    let trimmed = source.trim_start();
    if !trimmed.starts_with("---") {
        return (map, source);
    }
    let rest = &trimmed[3..];
    let Some(end) = rest.find("\n---") else {
        return (map, source);
    };
    let fm = &rest[..end];
    let body = rest[end + 4..].trim_start_matches('\n');
    for line in fm.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some((k, v)) = line.split_once(':') {
            map.insert(k.trim().to_owned(), v.trim().to_owned());
        }
    }
    (map, body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::site::CHARTER_RELEASE;

    #[test]
    fn parses_why_charter_shape() {
        let src = include_str!("../../content/docs/why-charter.md");
        let doc = parse(src);
        assert_eq!(doc.title, "Why Charter");
        assert!(
            doc.sections
                .iter()
                .any(|s| s.title == "Stop hand-writing your API.")
        );
        let cards = doc
            .sections
            .iter()
            .find(|s| s.title == "Stop hand-writing your API.")
            .unwrap()
            .blocks
            .iter()
            .find_map(|b| match b {
                Block::Cards(c) => Some(c.len()),
                _ => None,
            });
        assert_eq!(cards, Some(2));
    }

    #[test]
    fn parses_requirements_guide() {
        let src = include_str!("../../content/docs/requirements.md");
        let doc = parse(src);
        assert_eq!(doc.title, "Requirements");
        assert!(!doc.draft);
        assert!(doc.open_questions.is_empty());
        assert!(
            doc.sections
                .iter()
                .any(|s| s.title == "Database role privileges")
        );
        assert!(
            doc.sections
                .iter()
                .any(|s| s.title == "Database connection")
        );
        assert_eq!(doc.next_href.as_deref(), Some("/docs/quickstart/"));
    }

    #[test]
    fn parses_mail_and_org_guides() {
        let mail = parse(include_str!("../../content/docs/mail.md"));
        assert_eq!(mail.title, "Mail");
        assert!(mail.sections.iter().any(|s| s.title == "Choose a mailer"));

        let orgs = parse(include_str!("../../content/docs/organizations.md"));
        assert_eq!(orgs.title, "Organizations");

        let invites = parse(include_str!("../../content/docs/invitations.md"));
        assert_eq!(invites.title, "Invitations");

        let sso = parse(include_str!("../../content/docs/sso.md"));
        assert_eq!(sso.title, "SSO");
        assert_eq!(sso.next_href.as_deref(), Some("/docs/mail/"));
    }

    #[test]
    fn parses_opentelemetry_guide() {
        let doc = parse(include_str!("../../content/docs/opentelemetry.md"));
        assert_eq!(doc.title, "OpenTelemetry");
        assert!(!doc.draft);
        assert!(
            doc.sections
                .iter()
                .any(|s| s.title == "Step 2: Set the export endpoint")
        );
        assert_eq!(
            doc.next_href.as_deref(),
            Some("/docs/environment-variables/")
        );
    }

    #[test]
    fn parses_install_on_ubuntu_guide() {
        let src = include_str!("../../content/docs/install-on-ubuntu.md");
        let doc = parse(src);
        assert_eq!(doc.title, "Install on Ubuntu");
        assert!(!doc.draft);
        assert!(doc.open_questions.is_empty());
        assert!(
            doc.sections
                .iter()
                .any(|s| s.title == "Supervise with systemd")
        );
        assert!(doc.sections.iter().any(|s| s.title == "Prepare the host"));
    }

    #[test]
    fn parses_mutual_tls_cloudflare_guide() {
        let src = include_str!("../../content/docs/mutual-tls-cloudflare.md");
        let doc = parse(src);
        assert_eq!(doc.title, "Mutual TLS with Cloudflare");
        assert!(!doc.draft);
        assert!(doc.open_questions.is_empty());
        assert!(
            doc.sections
                .iter()
                .any(|s| s.title == "Enable Authenticated Origin Pulls")
        );
        assert!(
            doc.sections
                .iter()
                .any(|s| s.title == "Point the domain through Cloudflare")
        );
    }

    #[test]
    fn parses_quickstart() {
        let src = include_str!("../../content/docs/quickstart.md");
        let doc = parse(src);
        assert_eq!(doc.title, "Quickstart");
        assert!(!doc.draft);
        assert!(doc.open_questions.is_empty());
        assert_eq!(doc.next_href.as_deref(), Some("/docs/config-file/"));
        for title in [
            "What you need",
            "Create the project",
            "Start Charter",
            "Connect an agent",
            "View the API",
            "Review and commit",
            "Run Charter on the host",
        ] {
            assert!(
                doc.sections.iter().any(|s| s.title == title),
                "missing section {title}"
            );
        }
        assert!(
            src.contains(&format!("ghcr.io/snaapi/charter:{CHARTER_RELEASE}")),
            "quickstart image tag must match CHARTER_RELEASE ({CHARTER_RELEASE})"
        );
        assert!(src.contains("command: [\"dev\"]"));
        assert!(src.contains("\"127.0.0.1:3000:3000\""));
        assert!(src.contains("DATABASE_URL=postgres://charter:charter@postgres:5432/charter"));
    }

    #[test]
    fn parses_docker_deploy_guide() {
        let src = include_str!("../../content/docs/docker.md");
        let doc = parse(src);
        assert_eq!(doc.title, "Deploy with Docker");
        assert!(
            src.contains(&format!("ghcr.io/snaapi/charter:{CHARTER_RELEASE}")),
            "docker guide image tag must match CHARTER_RELEASE ({CHARTER_RELEASE})"
        );
        assert!(!doc.draft);
        assert!(doc.open_questions.is_empty());
        assert!(
            doc.sections
                .iter()
                .any(|s| s.title == "Step 1: Create a Compose file")
        );
        let networking = doc
            .sections
            .iter()
            .find(|s| s.title == "Docker networking")
            .expect("networking section");
        assert!(
            networking
                .blocks
                .iter()
                .filter(|b| matches!(b, Block::Table { .. }))
                .count()
                >= 2
        );
        let update = doc
            .sections
            .iter()
            .find(|s| s.title == "Update Charter")
            .expect("update section");
        assert!(
            update
                .blocks
                .iter()
                .any(|b| matches!(b, Block::List(ListKind::Ordered, items) if items.len() == 3))
        );
    }

    #[test]
    fn parses_digitalocean_app_platform_guide() {
        let src = include_str!("../../content/docs/digitalocean-app-platform.md");
        let doc = parse(src);
        assert_eq!(doc.title, "DigitalOcean App Platform");
        assert!(!doc.draft);
        assert!(doc.open_questions.is_empty());
        assert!(
            doc.sections
                .iter()
                .any(|s| s.title == "Attach the managed database")
        );
        assert!(doc.sections.iter().any(|s| s.title == "Example app spec"));
    }

    #[test]
    fn splits_code_spans_out_of_text() {
        assert_eq!(
            inlines("run `charter dev` now"),
            vec![
                Inline::Text("run ".to_owned()),
                Inline::Code("charter dev".to_owned()),
                Inline::Text(" now".to_owned()),
            ]
        );
    }

    #[test]
    fn leaves_an_unclosed_backtick_literal() {
        assert_eq!(inlines("a `b"), vec![Inline::Text("a `b".to_owned())]);
    }

    #[test]
    fn splits_bold_out_of_text_but_not_code() {
        assert_eq!(
            inlines("**Flags** and `**x**`"),
            vec![
                Inline::Strong("Flags".to_owned()),
                Inline::Text(" and ".to_owned()),
                Inline::Code("**x**".to_owned()),
            ]
        );
    }

    #[test]
    fn leaves_unclosed_bold_literal() {
        assert_eq!(inlines("a **b"), vec![Inline::Text("a **b".to_owned())]);
    }

    #[test]
    fn splits_markdown_links_out_of_text() {
        assert_eq!(
            inlines("see the [Install](/docs/install/) page"),
            vec![
                Inline::Text("see the ".to_owned()),
                Inline::Link {
                    text: "Install".to_owned(),
                    href: "/docs/install/".to_owned(),
                },
                Inline::Text(" page".to_owned()),
            ]
        );
        assert_eq!(
            inlines("read [Cloudflare's guide](https://developers.cloudflare.com/ssl/)"),
            vec![
                Inline::Text("read ".to_owned()),
                Inline::Link {
                    text: "Cloudflare's guide".to_owned(),
                    href: "https://developers.cloudflare.com/ssl/".to_owned(),
                },
            ]
        );
    }

    #[test]
    fn leaves_incomplete_links_literal() {
        assert_eq!(
            inlines("see [Install](/docs/install"),
            vec![Inline::Text("see [Install](/docs/install".to_owned())]
        );
        assert_eq!(
            inlines("not a `[path](/docs/x/)` in code"),
            vec![
                Inline::Text("not a ".to_owned()),
                Inline::Code("[path](/docs/x/)".to_owned()),
                Inline::Text(" in code".to_owned()),
            ]
        );
    }

    #[test]
    fn parses_subheadings_and_ends_paragraphs_at_them() {
        let doc = parse("---\ntitle: T\n---\n## S\n\ntext\n### `charter dev`\n##### deep\n");
        let blocks = &doc.sections[0].blocks;
        assert_eq!(doc.sections.len(), 1);
        assert_eq!(doc.sections[0].id, "s");
        assert!(matches!(&blocks[0], Block::Paragraph(_)));
        assert!(matches!(
            &blocks[1],
            Block::Heading { level: Level::H3, text, id }
                if text == &[Inline::Code("charter dev".to_owned())] && id == "charter-dev"
        ));
        assert!(matches!(
            &blocks[2],
            Block::Heading {
                level: Level::H5,
                id,
                ..
            } if id == "deep"
        ));
    }

    #[test]
    fn slugify_lowercases_and_hyphenates() {
        assert_eq!(slugify("Set up the project"), "set-up-the-project");
        assert_eq!(slugify("`charter serve`"), "charter-serve");
        assert_eq!(slugify("TLS / mTLS"), "tls-mtls");
        assert_eq!(slugify("  "), "section");
    }

    #[test]
    fn duplicate_headings_get_numeric_suffixes() {
        let doc = parse("---\ntitle: T\n---\n## Install\n\n### Steps\n\n## Install\n\n### Steps\n");
        assert_eq!(doc.sections[0].id, "install");
        assert_eq!(doc.sections[1].id, "install-1");
        assert!(matches!(
            &doc.sections[0].blocks[0],
            Block::Heading { id, .. } if id == "steps"
        ));
        assert!(matches!(
            &doc.sections[1].blocks[0],
            Block::Heading { id, .. } if id == "steps-1"
        ));
    }

    #[test]
    fn allocates_past_a_natural_slug_that_matches_a_suffix() {
        // "Foo" → foo; second "Foo" → foo-1; "Foo 1" slugifies to foo-1 too,
        // so the next free id is foo-1-1 (not a second claim on foo-1).
        let doc = parse("---\ntitle: T\n---\n## Foo\n\n## Foo\n\n## Foo 1\n");
        assert_eq!(doc.sections[0].id, "foo");
        assert_eq!(doc.sections[1].id, "foo-1");
        assert_eq!(doc.sections[2].id, "foo-1-1");
    }

    #[test]
    fn open_questions_reserves_its_fragment_id() {
        let doc = parse("---\ntitle: T\nopen_questions: one\n---\n## Open questions\n\nbody\n");
        assert_eq!(doc.sections[0].id, "open-questions-1");
    }

    #[test]
    fn nests_indented_list_items_under_the_previous_item() {
        let doc = parse("---\ntitle: T\n---\n## S\n\n- one\n  - sub\n- two\n");
        let Block::List(ListKind::Unordered, items) = &doc.sections[0].blocks[0] else {
            panic!("expected an unordered list");
        };
        assert_eq!(items.len(), 2);
        assert_eq!(
            items[0].children,
            vec![vec![Inline::Text("sub".to_owned())]]
        );
        assert!(items[1].children.is_empty());
    }

    #[test]
    fn parses_ordered_lists() {
        let doc = parse(
            "---\ntitle: T\n---\n## S\n\n1. Pick a tag from [Install](/docs/install/).\n2. Change the `image:` line.\n3. Pull and recreate:\n",
        );
        let Block::List(ListKind::Ordered, items) = &doc.sections[0].blocks[0] else {
            panic!(
                "expected an ordered list, got {:?}",
                doc.sections[0].blocks[0]
            );
        };
        assert_eq!(items.len(), 3);
        assert!(matches!(
            &items[0].text[..],
            [Inline::Text(a), Inline::Link { text, href }, Inline::Text(b)]
                if a == "Pick a tag from "
                    && text == "Install"
                    && href == "/docs/install/"
                    && b == "."
        ));
        assert!(matches!(
            &items[1].text[..],
            [Inline::Text(a), Inline::Code(code), Inline::Text(b)]
                if a == "Change the " && code == "image:" && b == " line."
        ));
    }

    #[test]
    fn parses_pipe_tables() {
        let doc = parse(
            "---\ntitle: T\n---\n## S\n\n### Linux\n\n| Connection | Address |\n| --- | --- |\n| Host to Charter | `localhost:3000` |\n| Charter to API | `api:3001` |\n",
        );
        let blocks = &doc.sections[0].blocks;
        assert!(matches!(
            &blocks[0],
            Block::Heading {
                level: Level::H3,
                ..
            }
        ));
        let Block::Table { headers, rows } = &blocks[1] else {
            panic!("expected a table, got {:?}", blocks[1]);
        };
        assert_eq!(headers.len(), 2);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].len(), 2);
        assert!(matches!(
            &rows[0][1][..],
            [Inline::Code(code)] if code == "localhost:3000"
        ));
    }

    #[test]
    fn parses_emphasis_alongside_strong() {
        assert_eq!(
            inlines("present *to* Cloudflare"),
            vec![
                Inline::Text("present ".to_owned()),
                Inline::Emphasis("to".to_owned()),
                Inline::Text(" Cloudflare".to_owned()),
            ]
        );
        assert_eq!(
            inlines("**Flags** and *notes*"),
            vec![
                Inline::Strong("Flags".to_owned()),
                Inline::Text(" and ".to_owned()),
                Inline::Emphasis("notes".to_owned()),
            ]
        );
    }

    #[test]
    fn parses_a_note_with_paragraphs_and_a_list() {
        let doc = parse(
            "---\ntitle: T\n---\n## S\n\nbefore\n> [!Warning]\n> one\n> `two`\n>\n> - a\n>   - b\n\nafter\n",
        );
        let blocks = &doc.sections[0].blocks;
        assert!(matches!(&blocks[0], Block::Paragraph(_)));
        let Block::Note(note) = &blocks[1] else {
            panic!("expected a note, got {:?}", blocks[1]);
        };
        assert_eq!(note.tone, Tone::Warning);
        assert!(!note.collapsed);
        assert!(matches!(&note.blocks[0], NoteBlock::Paragraph(runs) if runs.len() == 2));
        assert!(matches!(&note.blocks[1], NoteBlock::List(items) if items[0].children.len() == 1));
        assert!(matches!(&blocks[2], Block::Paragraph(_)));
    }

    #[test]
    fn a_trailing_dash_starts_a_note_collapsed() {
        let doc = parse("---\ntitle: T\n---\n## S\n\n> [!DANGER]-\n> hi\n");
        assert!(matches!(
            &doc.sections[0].blocks[0],
            Block::Note(Note {
                tone: Tone::Danger,
                collapsed: true,
                ..
            })
        ));
    }

    #[test]
    fn leaves_an_unknown_note_kind_as_text() {
        let doc = parse("---\ntitle: T\n---\n## S\n\n> [!TIP]\n> hi\n");
        assert!(matches!(&doc.sections[0].blocks[0], Block::Paragraph(_)));
    }

    #[test]
    fn parses_fences_and_lists() {
        let doc = parse("---\ntitle: T\n---\n## S\n\n```sh\ncharter dev\n```\n\n- one\n- `two`\n");
        let blocks = &doc.sections[0].blocks;
        assert!(matches!(
            &blocks[0],
            Block::Code { lang: Some(lang), code } if lang == "sh" && code == "charter dev"
        ));
        assert!(matches!(&blocks[1], Block::List(ListKind::Unordered, items) if items.len() == 2));
    }

    #[test]
    fn keeps_fence_language_and_allows_bare_fences() {
        let doc = parse("---\ntitle: T\n---\n## S\n\n```TOML\na = 1\n```\n\n```\nplain\n```\n");
        let blocks = &doc.sections[0].blocks;
        assert!(matches!(
            &blocks[0],
            Block::Code { lang: Some(lang), code } if lang == "toml" && code == "a = 1"
        ));
        assert!(matches!(
            &blocks[1],
            Block::Code { lang: None, code } if code == "plain"
        ));
    }
}
