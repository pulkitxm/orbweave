mod annotations;
mod budget;
mod cmap;
mod columns;
mod content;
mod document;
mod encoding;
mod filters;
mod font;
mod glyph_names;
mod glyphs;
mod inflate;
mod layout;
mod line;
mod lock;
mod lzw;
mod metrics;
mod object;
mod pages;
mod parser;
mod repair;
#[cfg(test)]
mod testing;
#[cfg(test)]
mod tests;

use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::time::Duration;

use budget::Budget;
use content::{Fonts, page_text};
use document::Document;
use layout::OUTPUT_LIMIT;
use pages::Pages;

use crate::slices::env::PdfRefusal;

const MAX_FILE: u64 = 256 << 20;
const TIME: Duration = Duration::from_secs(5);

fn contents(path: &Path) -> Option<Vec<u8>> {
    let file = File::open(path).ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > MAX_FILE {
        return None;
    }
    let mut data = Vec::with_capacity(meta.len() as usize);
    file.take(MAX_FILE).read_to_end(&mut data).ok()?;
    Some(data)
}

pub(crate) fn text(path: &Path) -> Option<String> {
    read(&contents(path)?, TIME)
}

pub(crate) fn refusal(path: &Path) -> PdfRefusal {
    let data = contents(path).unwrap_or_default();
    Document::open(&data, &Budget::new(TIME)).err().unwrap_or(PdfRefusal::NoText)
}

fn read(data: &[u8], time: Duration) -> Option<String> {
    let budget = Budget::new(time);
    let document = Document::open(data, &budget).ok()?;
    let mut fonts = Fonts::default();
    let mut found = join(&document, Pages::of_tree(&document), &mut fonts);
    if found.is_none() && document.repair() {
        found = join(&document, Pages::of_tree(&document), &mut fonts);
    }
    if found.is_none() {
        found = join(&document, Pages::of_objects(&document), &mut fonts);
    }
    found.filter(|text| !text.is_empty() && document.readable())
}

fn join(document: &Document<'_>, pages: Pages<'_>, fonts: &mut Fonts) -> Option<String> {
    let mut joined = None;
    for page in pages {
        let text = page_text(document, fonts, &page);
        let joined: &mut String = joined.get_or_insert_default();
        if !joined.is_empty() && !text.is_empty() {
            joined.push_str("\n\n");
        }
        joined.push_str(&text);
        if joined.len() > OUTPUT_LIMIT {
            break;
        }
    }
    joined
}

#[cfg(all(test, target_os = "linux"))]
pub(crate) fn sample_file(text: &str) -> Vec<u8> {
    let (builder, root) = testing::sample(&[text]);
    builder.classic(root, "")
}
