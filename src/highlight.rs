use std::{collections::HashMap, sync::LazyLock};

use log::error;
use tree_sitter_highlight::{HighlightConfiguration, Highlighter, HtmlRenderer};

// https://docs.rs/tree-sitter-highlight/latest/tree_sitter_highlight/
pub const NAMES: [&str; 27] = [
    "attribute",
    "comment",
    "constant",
    "constant.builtin",
    "constructor",
    "embedded",
    "function",
    "function.builtin",
    "keyword",
    "module",
    "number",
    "operator",
    "property",
    "property.builtin",
    "punctuation",
    "punctuation.bracket",
    "punctuation.delimiter",
    "punctuation.special",
    "string",
    "string.special",
    "tag",
    "type",
    "type.builtin",
    "type.interface",
    "variable",
    "variable.builtin",
    "variable.parameter",
];

struct Lang {
    tags: &'static [&'static str],
    build: fn() -> anyhow::Result<HighlightConfiguration>,
}

static LANGS: &[Lang] = &[
    Lang {
        tags: &["basic2"],
        build: || {
            HighlightConfiguration::new(
                tree_sitter_basic2::LANGUAGE.into(),
                "basic2",
                tree_sitter_basic2::HIGHLIGHTS_QUERY,
                "",
                "",
            )
            .map_err(Into::into)
        },
    },
    Lang {
        tags: &["python", "py"],
        build: || {
            HighlightConfiguration::new(
                tree_sitter_python::LANGUAGE.into(),
                "python",
                tree_sitter_python::HIGHLIGHTS_QUERY,
                "",
                "",
            )
            .map_err(Into::into)
        },
    },
    Lang {
        tags: &["rust", "rs"],
        build: || {
            HighlightConfiguration::new(
                tree_sitter_rust::LANGUAGE.into(),
                "rust",
                tree_sitter_rust::HIGHLIGHTS_QUERY,
                "",
                "",
            )
            .map_err(Into::into)
        },
    },
    Lang {
        tags: &["javascript", "js", "jsx"],
        build: || {
            let q = [
                tree_sitter_javascript::HIGHLIGHT_QUERY,
                tree_sitter_javascript::JSX_HIGHLIGHT_QUERY,
            ]
            .join("\n");
            HighlightConfiguration::new(
                tree_sitter_javascript::LANGUAGE.into(),
                "javascript",
                &q,
                "",
                tree_sitter_javascript::LOCALS_QUERY,
            )
            .map_err(Into::into)
        },
    },
    Lang {
        tags: &["typescript", "ts"],
        build: || {
            let q = [
                tree_sitter_javascript::HIGHLIGHT_QUERY,
                tree_sitter_typescript::HIGHLIGHTS_QUERY,
            ]
            .join("\n");
            HighlightConfiguration::new(
                tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
                "typescript",
                &q,
                "",
                tree_sitter_typescript::LOCALS_QUERY,
            )
            .map_err(Into::into)
        },
    },
    Lang {
        tags: &["tsx"],
        build: || {
            let q = [
                tree_sitter_javascript::HIGHLIGHT_QUERY,
                tree_sitter_javascript::JSX_HIGHLIGHT_QUERY,
                tree_sitter_typescript::HIGHLIGHTS_QUERY,
            ]
            .join("\n");
            HighlightConfiguration::new(
                tree_sitter_typescript::LANGUAGE_TSX.into(),
                "tsx",
                &q,
                "",
                tree_sitter_typescript::LOCALS_QUERY,
            )
            .map_err(Into::into)
        },
    },
    Lang {
        tags: &["haskell", "hs"],
        build: || {
            HighlightConfiguration::new(
                tree_sitter_haskell::LANGUAGE.into(),
                "haskell",
                tree_sitter_haskell::HIGHLIGHTS_QUERY,
                "",
                tree_sitter_haskell::LOCALS_QUERY,
            )
            .map_err(Into::into)
        },
    },
];

static CONFIGS: LazyLock<HashMap<&'static str, HighlightConfiguration>> = LazyLock::new(|| {
    let mut map = HashMap::new();
    for lang in LANGS {
        match (lang.build)() {
            Ok(mut cfg) => {
                cfg.configure(&NAMES);
                // keyed by the canonical (first) tag; aliases go through `canonical`
                map.insert(lang.tags[0], cfg);
            }
            Err(e) => error!("highlight: failed to build {}: {e}", lang.tags[0]),
        }
    }
    map
});

static ATTRS: LazyLock<Vec<String>> = LazyLock::new(|| {
    NAMES
        .iter()
        .map(|n| format!("class=\"hl-{}\"", n.replace('.', "-")))
        .collect()
});

pub fn canonical(tag: &str) -> Option<&'static str> {
    LANGS
        .iter()
        .find(|l| l.tags.iter().any(|t| t.eq_ignore_ascii_case(tag)))
        .map(|l| l.tags[0])
}

pub fn highlight(tag: &str, code: &str) -> Option<String> {
    let lang = canonical(tag)?;
    let mut out = format!("<pre><code class=\"hl language-{lang}\">");

    let rendered = CONFIGS.get(lang).and_then(|cfg| {
        let mut hl = Highlighter::new();
        let events = hl.highlight(cfg, code.as_bytes(), None, None, |_| None).ok()?;
        let mut r = HtmlRenderer::new();
        r.render(events, code.as_bytes(), &|h, buf| {
            buf.extend(ATTRS[h.0].as_bytes())
        })
        .ok()?;
        Some(String::from_utf8_lossy(&r.html).into_owned())
    });

    match rendered {
        Some(html) => out.push_str(&html),
        None => {
            for c in code.chars() {
                match c {
                    '&' => out.push_str("&amp;"),
                    '<' => out.push_str("&lt;"),
                    '>' => out.push_str("&gt;"),
                    c => out.push(c),
                }
            }
        }
    }

    out.push_str("</code></pre>\n");
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_language_highlights() {
        let samples = [
            ("basic2", "let x = 1"),
            ("py", "def f(x):\n    return \"a\" + 1  # hi\n"),
            ("rs", "fn main() { let x: u32 = 1; // hi\n}"),
            ("js", "const f = (x) => \"a\" + 1; // hi"),
            ("ts", "const f = (x: number): string => \"a\"; // hi"),
            ("tsx", "const A = () => <div className=\"a\">{1}</div>;"),
            ("hs", "main :: IO ()\nmain = putStrLn \"a\" -- hi\n"),
        ];
        for (tag, code) in samples {
            let html = highlight(tag, code).unwrap_or_else(|| panic!("{tag}: unknown"));
            assert!(html.contains("<span"), "{tag}: no spans in {html}");
        }
        for l in LANGS {
            assert!(CONFIGS.contains_key(l.tags[0]), "{} failed to build", l.tags[0]);
        }
    }

    #[test]
    fn unknown_language_is_none() {
        assert!(highlight("brainfuck", "+").is_none());
    }
}
