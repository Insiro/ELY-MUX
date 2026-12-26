//! A note's body as Markdown, which another may have written: nothing in it opens or loads but a web link pressed.

use std::{path::Path, rc::Rc};

use ely_gpui_component::{
    documents::{MarkdownBlock, MarkdownReader, MarkdownRenderer, Pictures, markdown_tree},
    i18n::text,
};
use gpui::{App, IntoElement};

use crate::docs::{
    Block,
    links::{Link, link},
};

/// `body` drawn under `id`: web links open in the browser, others nowhere, and a picture draws only from its own bytes.
pub(super) fn markdown(id: u64, body: &str, cx: &App) -> MarkdownRenderer {
    // The line before it keeps a first --- a rule, as the renderer reads it, and a byte order mark goes, so both read one tree.
    let source = format!("\n{}", body.trim_start_matches('\u{feff}'));
    let refused = refused(&source);
    let mut renderer = MarkdownRenderer::new(("note-markdown", id as usize), source)
        .code(|id, language, code| (Block { id, language, code }).into_any_element())
        .on_link(|href, _, cx| match link(Path::new(""), href) {
            Link::External(url) => {
                log::info!("notes: a link opens {url}");
                cx.open_url(&url);
            }
            _ => log::info!("notes: a link to {href:?} opens nothing"),
        });
    if !refused.is_empty() {
        let why = text(cx, "et.notes.picture", &[]);
        let refused = refused.into_iter().map(|url| (url, Err(why.clone())));
        renderer = renderer.pictures(Rc::new(Pictures::from_iter(refused)));
    }
    renderer
}

/// The addresses of `source`'s pictures that would read a file or a server: a Windows share alone gives away the user's sign-in.
fn refused(source: &str) -> Vec<String> {
    // Every picture is written ![ or <img.
    if !source.contains(['!', '<']) {
        return Vec::new();
    }
    let root = markdown_tree(source);
    let reader = MarkdownReader::joined(source, &root);
    let mut blocks = Vec::new();
    for node in root.children().into_iter().flatten() {
        reader.block(node, &mut blocks);
    }
    let mut found = Vec::new();
    pictures(&blocks, &mut found);
    found.retain(|url| !inline(url));
    found
}

/// Whether `url` holds the picture itself; an SVG may name files of its own.
fn inline(url: &str) -> bool {
    let head = url.trim().split(',').next().unwrap_or_default();
    let head = head.to_ascii_lowercase();
    head.starts_with("data:") && !head.contains("svg")
}

fn pictures(blocks: &[MarkdownBlock], found: &mut Vec<String>) {
    for block in blocks {
        match block {
            MarkdownBlock::Image { url, .. } => found.push(url.clone()),
            MarkdownBlock::Quote(body)
            | MarkdownBlock::Footnote { body, .. }
            | MarkdownBlock::Alert { body, .. } => pictures(body, found),
            MarkdownBlock::List { items, .. } => {
                items.iter().for_each(|(_, body)| pictures(body, found))
            }
            MarkdownBlock::Table { head, rows, .. } => {
                let cells = head.iter().chain(rows.iter().flatten());
                cells.for_each(|cell| pictures(cell, found));
            }
            MarkdownBlock::Paragraph(_)
            | MarkdownBlock::Heading(..)
            | MarkdownBlock::Code { .. }
            | MarkdownBlock::Rule
            | MarkdownBlock::Math(_)
            | MarkdownBlock::Toc(_)
            | MarkdownBlock::FrontMatter { .. } => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_picture_loads_from_a_file_or_a_server_wherever_it_stands() {
        for (at, written) in [
            "![a](URL)",
            "# Title ![a](URL)",
            "[![a](URL)](https://h.io)",
            "- one\n  - ![a](URL)",
            "> [!NOTE]\n> ![a](URL)",
            "| a |\n| - |\n| ![a](URL) |",
            "![a][ref]\n\n[ref]: URL",
            "[^1]\n\n[^1]: ![a](URL)",
            "---\n![a](URL)\n---",
        ]
        .into_iter()
        .enumerate()
        {
            for url in [
                "file://host/share/a.png",
                "/etc/a.png",
                "https://h.io/a.png",
            ] {
                let source = format!("\n{}", written.replace("URL", url));
                assert_eq!(refused(&source), [url], "{at}: {source}");
            }
        }
    }

    #[test]
    fn a_picture_of_its_own_bytes_draws_but_an_svg() {
        let own = "![a](data:image/png;base64,AAAA)";
        assert!(refused(own).is_empty());
        let svg = "data:image/SVG+xml;base64,AAAA";
        assert_eq!(refused(&format!("![a]({svg})")), [svg]);
        assert!(refused("wow! a < b").is_empty());
    }
}
