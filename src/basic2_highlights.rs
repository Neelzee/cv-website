use std::sync::LazyLock;

use tree_sitter_highlight::{Highlighter, HtmlRenderer};

use crate::{CFG, NAMES};

/// `class="hl-function-call"` and friends, indexed the same as `NAMES`
static ATTRS: LazyLock<Vec<String>> = LazyLock::new(|| {
    NAMES
        .iter()
        .map(|n| format!("class=\"hl-{}\"", n.replace('.', "-")))
        .collect()
});

/// Renders a `basic2` code block as `<pre><code>` HTML with `hl-*` spans.
/// Falls back to plain escaped text if highlighting fails.
pub fn highlight_b2(code: &str) -> String {
    let mut out = String::from("<pre><code class=\"language-basic2\">");

    let rendered = CFG.get().and_then(|cfg| {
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
    out
}
