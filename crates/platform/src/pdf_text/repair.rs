use std::collections::HashMap;

use super::document::{Document, find};
use super::object::Dict;
use super::parser::is_space;

const HEADER: usize = 1 << 16;
const MAX_GAP: usize = 8;
const MAX_DIGITS: usize = 10;
const SCAN_WORK: usize = 1 << 12;

#[derive(Default)]
pub(super) struct Found {
    pub(super) objects: HashMap<u32, usize>,
    pub(super) packed: Vec<(u32, usize)>,
    pub(super) trailers: Vec<Dict>,
}

fn back_over(data: &[u8], end: usize, most: usize, wanted: impl Fn(u8) -> bool) -> Option<usize> {
    let length = data.get(..end)?.iter().rev().take(most).take_while(|byte| wanted(**byte)).count();
    (length > 0).then(|| end - length)
}

fn header_before(data: &[u8], keyword: usize) -> Option<(u32, usize)> {
    let digit = |byte: u8| byte.is_ascii_digit();
    let generation = back_over(data, back_over(data, keyword, MAX_GAP, is_space).unwrap_or(keyword), MAX_DIGITS, digit)?;
    let end = back_over(data, generation, MAX_GAP, is_space)?;
    let start = back_over(data, end, MAX_DIGITS, digit)?;
    let number = std::str::from_utf8(data.get(start..end)?).ok()?.parse().ok()?;
    Some((number, start))
}

pub(super) fn scan(document: &Document<'_>) -> Found {
    let data = document.data;
    let mut found = Found::default();
    let mut object: Option<(u32, usize)> = None;
    let mut streams_close = true;
    let (mut at, mut checked) = (0, 0);
    while let Some(step) = data.get(at..).and_then(|rest| rest.iter().position(|byte| matches!(byte, b'o' | b's' | b't'))) {
        at += step;
        if at - checked >= SCAN_WORK {
            document.budget.spend(at - checked);
            checked = at;
        }
        if document.budget.exhausted() {
            break;
        }
        let rest = &data[at..];
        if rest.starts_with(b"obj") {
            if let Some((number, start)) = header_before(data, at) {
                found.objects.insert(number, start);
                object = Some((number, start));
            }
            at += 3;
        } else if rest.starts_with(b"stream\r") || rest.starts_with(b"stream\n") {
            if let Some((number, start)) = object.take() {
                let header = &data[at.saturating_sub(HEADER).max(start)..at];
                if find(header, b"/ObjStm", 0).is_some() {
                    found.packed.push((number, start));
                } else if find(header, b"/XRef", 0).is_some()
                    && let Some(open) = find(header, b"<<", 0)
                {
                    found.trailers.extend(document.parser(at - header.len() + open).dict());
                }
                let end = if streams_close { find(data, b"endstream", at) } else { None };
                streams_close = end.is_some();
                at = end.unwrap_or(at);
            }
            at += 6;
        } else if rest.starts_with(b"trailer") {
            at += 7;
            found.trailers.extend(document.parser(at).dict());
        } else {
            at += 1;
        }
    }
    found
}
