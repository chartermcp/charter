//! Server-side fence highlighting via syntect (two-face syntax pack), mapped
//! onto docs terminal token classes.

use std::sync::LazyLock;

use two_face::re_exports::syntect::easy::ScopeRangeIterator;
use two_face::re_exports::syntect::parsing::{
    ParseState, Scope, ScopeStack, SyntaxReference, SyntaxSet,
};
use two_face::re_exports::syntect::util::LinesWithEndings;

/// One highlighted run of text inside a fence. `class` is a `.doc-code` token
/// class, or `None` for the default terminal foreground.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
    pub class: Option<&'static str>,
    pub text: String,
}

static SYNTAX_SET: LazyLock<SyntaxSet> = LazyLock::new(two_face::syntax::extra_newlines);

/// Highlight `code` for an optional fence language. Unknown or missing langs
/// render as a single plain token (still escaped by the view layer).
pub fn tokens(lang: Option<&str>, code: &str) -> Vec<Token> {
    let Some(syntax) = lang.and_then(syntax_for) else {
        return vec![Token {
            class: None,
            text: code.to_owned(),
        }];
    };
    highlight_with(syntax, code)
}

fn syntax_for(lang: &str) -> Option<&'static SyntaxReference> {
    let set = &*SYNTAX_SET;
    let lowered = lang.trim().to_ascii_lowercase();
    if lowered.is_empty() {
        return None;
    }
    let name = match lowered.as_str() {
        "sh" | "bash" | "shell" | "zsh" | "shellsession" => "Bourne Again Shell (bash)",
        "toml" => "TOML",
        "json" | "jsonc" => "JSON",
        "yaml" | "yml" => "YAML",
        "sql" => "SQL",
        other => other,
    };
    set.find_syntax_by_name(name)
        .or_else(|| set.find_syntax_by_extension(name))
        .or_else(|| set.find_syntax_by_token(name))
}

fn highlight_with(syntax: &SyntaxReference, code: &str) -> Vec<Token> {
    let set = &*SYNTAX_SET;
    let mut state = ParseState::new(syntax);
    let mut stack = ScopeStack::new();
    let mut out = Vec::new();

    for line in LinesWithEndings::from(code) {
        let ops = match state.parse_line(line, set) {
            Ok(ops) => ops,
            Err(_) => {
                push_plain(&mut out, line);
                continue;
            }
        };
        for (range, op) in ScopeRangeIterator::new(&ops, line) {
            if stack.apply(op).is_err() {
                push_plain(&mut out, &line[range]);
                continue;
            }
            let text = &line[range];
            if text.is_empty() {
                continue;
            }
            push_token(&mut out, class_for(&stack), text);
        }
    }

    if out.is_empty() && !code.is_empty() {
        push_plain(&mut out, code);
    }
    out
}

fn push_plain(out: &mut Vec<Token>, text: &str) {
    push_token(out, None, text);
}

fn push_token(out: &mut Vec<Token>, class: Option<&'static str>, text: &str) {
    if text.is_empty() {
        return;
    }
    match out.last_mut() {
        Some(prev) if prev.class == class => prev.text.push_str(text),
        _ => out.push(Token {
            class,
            text: text.to_owned(),
        }),
    }
}

/// Map TextMate scopes onto the site's restrained terminal palette.
fn class_for(stack: &ScopeStack) -> Option<&'static str> {
    if stack_has(stack, "comment") {
        return Some("tok-comment");
    }
    if stack_has(stack, "string") || stack_has(stack, "constant.character.escape") {
        return Some("tok-string");
    }
    if stack_has(stack, "constant") {
        return Some("tok-constant");
    }
    if stack_has(stack, "keyword")
        || stack_has(stack, "storage")
        || stack_has(stack, "keyword.operator")
    {
        return Some("tok-keyword");
    }
    if stack_has(stack, "entity.name.function") || stack_has(stack, "support.function") {
        return Some("tok-function");
    }
    if stack_has(stack, "entity.name.type")
        || stack_has(stack, "support.type")
        || stack_has(stack, "storage.type")
    {
        return Some("tok-type");
    }
    if stack_has(stack, "punctuation") || stack_has(stack, "meta.brace") {
        return Some("tok-punct");
    }
    None
}

fn stack_has(stack: &ScopeStack, name: &str) -> bool {
    let Ok(prefix) = Scope::new(name) else {
        return false;
    };
    stack
        .as_slice()
        .iter()
        .any(|scope| prefix.is_prefix_of(*scope))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_lang_is_plain() {
        let out = tokens(Some("not-a-real-lang"), "hello");
        assert_eq!(
            out,
            vec![Token {
                class: None,
                text: "hello".to_owned(),
            }]
        );
    }

    #[test]
    fn missing_lang_is_plain() {
        let out = tokens(None, "plain");
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].class, None);
        assert_eq!(out[0].text, "plain");
    }

    #[test]
    fn highlights_shell_comments_and_strings() {
        let out = tokens(Some("sh"), "# hi\necho \"x\"\n");
        assert!(
            out.iter()
                .any(|t| t.class == Some("tok-comment") && t.text.contains("# hi")),
            "expected a comment token, got {out:?}"
        );
        assert!(
            out.iter()
                .any(|t| t.class == Some("tok-string") && t.text.contains('x')),
            "expected a string token, got {out:?}"
        );
    }

    #[test]
    fn highlights_toml_keys_and_strings() {
        let out = tokens(Some("toml"), "name = \"properties\"\n");
        assert!(
            out.iter().any(|t| t.class == Some("tok-string")),
            "expected a string token, got {out:?}"
        );
        assert!(
            out.iter().any(|t| t.text.contains('=')),
            "expected punctuation/operator text, got {out:?}"
        );
    }

    #[test]
    fn docs_langs_resolve() {
        assert!(syntax_for("bash").is_some());
        assert!(syntax_for("zsh").is_some());
        assert!(syntax_for("shell").is_some());
        assert!(syntax_for("toml").is_some());
        assert!(syntax_for("json").is_some());
        assert!(syntax_for("yaml").is_some());
        assert!(syntax_for("sql").is_some());
    }

    #[test]
    fn json_must_not_use_bash_scopes() {
        let json = "{\n  \"mcpServers\": {\n    \"acme-api\": {\n      \"command\": \"charter\"\n    }\n  }\n}\n";
        let as_sh = tokens(Some("sh"), json);
        let as_json = tokens(Some("json"), json);
        assert!(
            as_json.iter().any(|t| t.class == Some("tok-string")),
            "json lang should color strings, got {as_json:?}"
        );
        // Bash treats `{` / `}` as grouping and paints them as keywords/punct.
        assert!(
            as_sh
                .iter()
                .any(|t| t.class == Some("tok-keyword") || t.class == Some("tok-punct")),
            "expected bash to invent scopes on JSON braces, got {as_sh:?}"
        );
        assert_ne!(
            as_sh, as_json,
            "shell and json highlighting must diverge on Claude Desktop config"
        );
    }

    #[test]
    fn plain_lang_emits_a_single_unscoped_token() {
        let prompt = "Build a small library API with Charter Admin MCP.\n";
        let plain = tokens(None, prompt);
        assert_eq!(
            plain,
            vec![Token {
                class: None,
                text: prompt.to_owned(),
            }]
        );
    }
}
