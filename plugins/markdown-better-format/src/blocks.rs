//! Splits Markdown into its top-level blocks and prepares a block for display.

use pulldown_cmark::{Event, Options, Parser, Tag};
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Markdown,
    /// The properties between `---` lines at the top of the file.
    Properties,
}

fn options() -> Options {
    Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_MATH
        | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS
}

/// Widens `range` to whole lines and drops the blank lines around it.
fn tidy(text: &str, range: Range<usize>, floor: usize) -> Option<Range<usize>> {
    let part = &text[range.clone()];
    let body = part.trim_start_matches([' ', '\t', '\r', '\n']);
    if body.trim_end().is_empty() {
        return None;
    }
    let first = range.end - body.len();
    let line = text[..first].rfind('\n').map_or(0, |at| at + 1);
    let end = range.start + part.trim_end().len();
    Some(line.max(floor)..end)
}

/// The blocks in order. They never overlap, and only white space lies between them.
pub fn split(text: &str) -> Vec<(Range<usize>, Kind)> {
    let mut found = Vec::new();
    let mut depth = 0usize;
    for (event, range) in Parser::new_ext(text, options()).into_offset_iter() {
        match event {
            Event::Start(tag) => {
                if depth == 0 {
                    let kind = if matches!(tag, Tag::MetadataBlock(_)) {
                        Kind::Properties
                    } else {
                        Kind::Markdown
                    };
                    found.push((range, kind));
                }
                depth += 1;
            }
            Event::End(_) => depth = depth.saturating_sub(1),
            _ if depth == 0 => found.push((range, Kind::Markdown)),
            _ => {}
        }
    }
    let mut out: Vec<(Range<usize>, Kind)> = Vec::new();
    let mut at = 0;
    for (range, kind) in found {
        let start = range.start.max(at);
        let end = range.end.max(start);
        // Link definitions produce no event but must stay reachable.
        if let Some(gap) = tidy(text, at..start, at)
            && text[gap.clone()].contains(|c: char| !c.is_whitespace())
        {
            // Indentation and markers on the line of the block belong to the block.
            let line = text[..start].rfind('\n').map_or(0, |n| n + 1);
            if gap.start < line {
                out.push((gap.start..gap.end.min(line), Kind::Markdown));
            }
        }
        if let Some(range) = tidy(text, start..end, at) {
            at = range.end;
            out.push((range, kind));
        }
    }
    if let Some(rest) = tidy(text, at..text.len(), at) {
        out.push((rest, Kind::Markdown));
    }
    out
}

/// Link definitions of the document, so that a block drawn alone still resolves its links.
pub fn definitions(text: &str) -> String {
    let parser = Parser::new_ext(text, options());
    let mut spans: Vec<_> = (parser.reference_definitions().iter())
        .map(|(_, def)| def.span.clone())
        .collect();
    spans.sort_by_key(|span| span.start);
    spans.iter().fold(String::new(), |mut all, span| {
        all.push_str(text[span.clone()].trim());
        all.push('\n');
        all
    })
}

/// Whether the source draws nothing, such as link definitions alone.
pub fn invisible(source: &str) -> bool {
    Parser::new_ext(source, options()).next().is_none()
}

/// The source to draw. Line breaks inside a paragraph stay visible, as in Obsidian.
pub fn display(source: &str, definitions: &str) -> String {
    let source = source.replace("\r\n", "\n");
    let mut out = String::with_capacity(source.len() + 16);
    let mut at = 0;
    for (event, range) in Parser::new_ext(&source, options()).into_offset_iter() {
        if matches!(event, Event::SoftBreak) && range.start >= at {
            out.push_str(&source[at..range.start]);
            out.push_str("  ");
            at = range.start;
        }
    }
    out.push_str(&source[at..]);
    if !definitions.is_empty() && source.contains('[') {
        out.push_str("\n\n");
        out.push_str(definitions);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parts(text: &str) -> Vec<&str> {
        split(text).into_iter().map(|(r, _)| &text[r]).collect()
    }

    #[test]
    fn blank_lines_belong_to_no_block() {
        assert_eq!(
            parts("# Título\n\n\n\num\ndois\n\n- a\n- b\n\n---\n\n| a |\n|---|\n| 1 |\n\n\n"),
            [
                "# Título",
                "um\ndois",
                "- a\n- b",
                "---",
                "| a |\n|---|\n| 1 |"
            ]
        );
        assert!(parts(" \n\n").is_empty());
    }

    #[test]
    fn code_keeps_its_blank_lines_and_indentation() {
        assert_eq!(
            parts("```sh\na\n\n\nb\n```\ntexto\n\n    indentado\n"),
            ["```sh\na\n\n\nb\n```", "texto", "    indentado"]
        );
    }

    #[test]
    fn properties_and_definitions_are_blocks() {
        let text = "---\ntags: [a]\n---\n# T\n\n[x]\n\n[x]: https://a.b\n\nfim";
        let kinds: Vec<_> = split(text).into_iter().map(|(_, k)| k).collect();
        assert_eq!(kinds[0], Kind::Properties);
        assert_eq!(
            parts(text),
            [
                "---\ntags: [a]\n---",
                "# T",
                "[x]",
                "[x]: https://a.b",
                "fim"
            ]
        );
        assert_eq!(
            display("[x]", &definitions(text)),
            "[x]\n\n[x]: https://a.b\n"
        );
    }

    #[test]
    fn everything_that_is_not_blank_is_in_exactly_one_block() {
        for text in [
            "a\r\n\r\n> b\r\n> c\r\n\r\n1. x\r\n\r\n   y\r\n",
            "<div>\n\n*a*\n\n</div>\n[^1]\n\n[^1]: nota\n",
            "[a]: b\n[c]: d\ntexto\n# é\n   - ç\n\n\tcod",
            "```\naberto\n\n",
        ] {
            let mut at = 0;
            for (range, _) in split(text) {
                assert!(range.start >= at, "{text:?}");
                assert!(text[at..range.start].trim().is_empty(), "{text:?}");
                at = range.end;
            }
            assert!(text[at..].trim().is_empty(), "{text:?}");
        }
    }

    #[test]
    fn line_breaks_show_only_in_running_text() {
        assert_eq!(display("a\r\nb", ""), "a  \nb");
        assert_eq!(display("```\na\nb\n```", ""), "```\na\nb\n```");
    }
}
