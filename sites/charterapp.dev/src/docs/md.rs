//! Minimal markdown → article blocks for docs (no MDX runtime).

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
    pub blocks: Vec<Block>,
}

#[derive(Debug)]
pub enum Block {
    Paragraph(Vec<Inline>),
    List(Vec<Vec<Inline>>),
    Code(String),
    Cards(Vec<(String, String)>),
}

/// A run of paragraph text: plain, or a `backticked` code span.
#[derive(Debug, PartialEq, Eq)]
pub enum Inline {
    Text(String),
    Code(String),
}

/// Split on backticks; an unclosed backtick stays literal.
pub fn inlines(text: &str) -> Vec<Inline> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find('`') {
        let Some(len) = rest[start + 1..].find('`') else {
            break;
        };
        if start > 0 {
            out.push(Inline::Text(rest[..start].to_owned()));
        }
        out.push(Inline::Code(rest[start + 1..start + 1 + len].to_owned()));
        rest = &rest[start + 2 + len..];
    }
    if !rest.is_empty() {
        out.push(Inline::Text(rest.to_owned()));
    }
    out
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

    let mut current: Option<Section> = None;
    let mut lines = body.lines().peekable();

    while let Some(line) = lines.next() {
        if let Some(title) = line.strip_prefix("## ") {
            if let Some(section) = current.take() {
                doc.sections.push(section);
            }
            current = Some(Section {
                title: title.trim().to_owned(),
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

        if line.trim().starts_with("```") {
            let mut code = Vec::new();
            for code_line in lines.by_ref() {
                if code_line.trim() == "```" {
                    break;
                }
                code.push(code_line);
            }
            if let Some(section) = current.as_mut() {
                section.blocks.push(Block::Code(code.join("\n")));
            }
            continue;
        }

        if line.trim().is_empty() {
            continue;
        }

        if let Some(first) = line.trim().strip_prefix("- ") {
            let mut items = vec![inlines(first)];
            while let Some(item) = lines.peek().and_then(|l| l.trim().strip_prefix("- ")) {
                items.push(inlines(item));
                lines.next();
            }
            if let Some(section) = current.as_mut() {
                section.blocks.push(Block::List(items));
            }
            continue;
        }

        // Collect paragraph until blank line or next heading / fence.
        let mut para = line.trim().to_owned();
        while let Some(next) = lines.peek() {
            let t = next.trim();
            if t.is_empty() || t.starts_with("## ") || t.starts_with("```") || t.starts_with("- ") {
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

    #[test]
    fn parses_why_charter_shape() {
        let src = include_str!("../../content/docs/why-charter.md");
        let doc = parse(src);
        assert_eq!(doc.title, "Why Charter");
        assert!(doc.sections.iter().any(|s| s.title == "Built on standards"));
        let cards = doc
            .sections
            .iter()
            .find(|s| s.title == "Built on standards")
            .unwrap()
            .blocks
            .iter()
            .find_map(|b| match b {
                Block::Cards(c) => Some(c.len()),
                _ => None,
            });
        assert_eq!(cards, Some(3));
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
    fn parses_fences_and_lists() {
        let doc = parse("---\ntitle: T\n---\n## S\n\n```sh\ncharter dev\n```\n\n- one\n- `two`\n");
        let blocks = &doc.sections[0].blocks;
        assert!(matches!(&blocks[0], Block::Code(code) if code == "charter dev"));
        assert!(matches!(&blocks[1], Block::List(items) if items.len() == 2));
    }
}
