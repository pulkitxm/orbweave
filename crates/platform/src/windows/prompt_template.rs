pub(crate) const MESSAGE: u16 = 100;
pub(crate) const FIELD: u16 = 101;

const OK: u16 = 1;
const CANCEL: u16 = 2;

const DIALOG_STYLE: u32 = 0x80C8_08C0;
const VISIBLE_CHILD: u32 = 0x5000_0000;
const TEXT_STYLE: u32 = VISIBLE_CHILD | 0x0080;
const FIELD_STYLE: u32 = VISIBLE_CHILD | 0x0081_0080;
const OK_STYLE: u32 = VISIBLE_CHILD | 0x0001_0001;
const CANCEL_STYLE: u32 = VISIBLE_CHILD | 0x0001_0000;

const BUTTON: u16 = 0x0080;
const EDIT: u16 = 0x0081;
const STATIC: u16 = 0x0082;

const FONT_SIZE: u16 = 9;
const FONT: &str = "Segoe UI";

struct Item {
    id: u16,
    class: u16,
    style: u32,
    place: [u16; 4],
    text: &'static str,
}

const ITEMS: [Item; 4] = [
    Item { id: MESSAGE, class: STATIC, style: TEXT_STYLE, place: [10, 10, 240, 48], text: "" },
    Item { id: FIELD, class: EDIT, style: FIELD_STYLE, place: [10, 62, 240, 14], text: "" },
    Item { id: OK, class: BUTTON, style: OK_STYLE, place: [146, 84, 50, 14], text: "OK" },
    Item { id: CANCEL, class: BUTTON, style: CANCEL_STYLE, place: [200, 84, 50, 14], text: "Cancel" },
];
const SIZE: [u16; 4] = [0, 0, 260, 106];

fn long(words: &mut Vec<u16>, value: u32) {
    words.extend([value as u16, (value >> 16) as u16]);
}

fn text(words: &mut Vec<u16>, value: &str) {
    words.extend(value.encode_utf16().chain([0]));
}

fn words() -> Vec<u16> {
    let mut words = Vec::new();
    long(&mut words, DIALOG_STYLE);
    long(&mut words, 0);
    words.push(ITEMS.len() as u16);
    words.extend(SIZE);
    words.extend([0, 0, 0]);
    words.push(FONT_SIZE);
    text(&mut words, FONT);
    for item in &ITEMS {
        if words.len() % 2 == 1 {
            words.push(0);
        }
        long(&mut words, item.style);
        long(&mut words, 0);
        words.extend(item.place);
        words.extend([item.id, 0xFFFF, item.class]);
        text(&mut words, item.text);
        words.push(0);
    }
    if words.len() % 2 == 1 {
        words.push(0);
    }
    words
}

pub(crate) fn template() -> Vec<u32> {
    words().as_chunks().0.iter().map(|[low, high]| u32::from(*low) | u32::from(*high) << 16).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_control_starts_on_a_whole_double_word() {
        let words = words();
        assert_eq!(words[4], 4);
        assert_eq!(words[12], FONT_SIZE);
        for item in &ITEMS {
            let class = words.windows(3).position(|part| part == [item.id, 0xFFFF, item.class]);
            let start = class.unwrap_or_else(|| panic!("control {}", item.id)) - 8;
            assert_eq!(start % 2, 0, "control {}", item.id);
            assert_eq!([words[start], words[start + 1]], [item.style as u16, (item.style >> 16) as u16]);
        }
        assert_eq!(template().len() * 2, words.len());
    }
}
