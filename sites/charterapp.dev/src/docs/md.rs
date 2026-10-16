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
    Paragraph(String),
    Cards(Vec<(String, String)>),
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

        if line.trim().is_empty() {
            continue;
        }

        // Collect paragraph until blank line or next heading / fence.
        let mut para = line.trim().to_owned();
        while let Some(next) = lines.peek() {
            let t = next.trim();
            if t.is_empty() || t.starts_with("## ") || t.starts_with("```") {
                break;
            }
            para.push(' ');
            para.push_str(lines.next().unwrap().trim());
        }
        if let Some(section) = current.as_mut() {
            section.blocks.push(Block::Paragraph(para));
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
}
