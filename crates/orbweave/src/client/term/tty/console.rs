use std::collections::VecDeque;

use super::Size;

const PROCESSED_INPUT: u32 = 0x0001;
const LINE_INPUT: u32 = 0x0002;
const ECHO_INPUT: u32 = 0x0004;
const WINDOW_INPUT: u32 = 0x0008;
const MOUSE_RECORDS: u32 = 0x0010;
const QUICK_EDIT: u32 = 0x0040;
const EXTENDED_FLAGS: u32 = 0x0080;
const TERMINAL_INPUT: u32 = 0x0200;

const PROCESSED_OUTPUT: u32 = 0x0001;
const WRAP_AT_END: u32 = 0x0002;
const TERMINAL_OUTPUT: u32 = 0x0004;
const NO_AUTO_RETURN: u32 = 0x0008;

const ALT_KEY: u16 = 0x12;

pub fn raw_input(saved: u32) -> u32 {
    saved & !(PROCESSED_INPUT | LINE_INPUT | ECHO_INPUT | MOUSE_RECORDS | QUICK_EDIT) | WINDOW_INPUT | EXTENDED_FLAGS | TERMINAL_INPUT
}

pub fn raw_output(saved: u32) -> u32 {
    saved | PROCESSED_OUTPUT | WRAP_AT_END | TERMINAL_OUTPUT | NO_AUTO_RETURN
}

pub fn window_size(left: i16, top: i16, right: i16, bottom: i16) -> Option<Size> {
    let cells = |first: i16, last: i16| u16::try_from(i32::from(last) - i32::from(first) + 1).ok().filter(|&count| count > 0);
    Some(Size { cols: cells(left, right)?, rows: cells(top, bottom)?, width: 0, height: 0 })
}

#[derive(Default)]
pub struct Keys {
    high: Option<u16>,
    bytes: VecDeque<u8>,
}

impl Keys {
    pub const fn new() -> Keys {
        Keys { high: None, bytes: VecDeque::new() }
    }

    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }

    pub fn press(&mut self, down: bool, key: u16, unit: u16, repeat: u16) {
        let composed_with_alt = !down && key == ALT_KEY;
        if unit == 0 || !(down || composed_with_alt) {
            return;
        }
        if (0xd800..0xdc00).contains(&unit) {
            if self.high.replace(unit).is_some() {
                self.push(char::REPLACEMENT_CHARACTER);
            }
            return;
        }
        let units: Vec<u16> = self.high.take().into_iter().chain([unit]).collect();
        for _ in 0..repeat.max(1) {
            for character in char::decode_utf16(units.iter().copied()) {
                self.push(character.unwrap_or(char::REPLACEMENT_CHARACTER));
            }
        }
    }

    fn push(&mut self, character: char) {
        self.bytes.extend(character.encode_utf8(&mut [0; 4]).as_bytes());
    }

    pub fn take(&mut self, buffer: &mut [u8]) -> usize {
        let mut count = self.bytes.len().min(buffer.len());
        while count > 0 && self.bytes.get(count).is_some_and(|byte| byte & 0xc0 == 0x80) {
            count -= 1;
        }
        for (slot, byte) in buffer.iter_mut().zip(self.bytes.drain(..count)) {
            *slot = byte;
        }
        count
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEFAULT_INPUT: u32 = 0x01f7;
    const INSERT_MODE: u32 = 0x0020;

    fn typed(units: &[u16]) -> Vec<u8> {
        let mut keys = Keys::new();
        for &unit in units {
            keys.press(true, 0, unit, 1);
            keys.press(false, 0, unit, 1);
        }
        let mut buffer = [0; 64];
        let count = keys.take(&mut buffer);
        buffer[..count].to_vec()
    }

    #[test]
    fn raw_input_hands_every_key_to_the_page_as_sequences() {
        let raw = raw_input(DEFAULT_INPUT);
        assert_eq!(raw & (PROCESSED_INPUT | LINE_INPUT | ECHO_INPUT | MOUSE_RECORDS | QUICK_EDIT), 0);
        assert_eq!(raw & (WINDOW_INPUT | EXTENDED_FLAGS | TERMINAL_INPUT), WINDOW_INPUT | EXTENDED_FLAGS | TERMINAL_INPUT);
        assert_eq!(raw & INSERT_MODE, DEFAULT_INPUT & INSERT_MODE);
        assert_eq!(raw_input(raw), raw);
        assert_eq!(raw_output(0x3), 0xf);
    }

    #[test]
    fn the_size_is_the_visible_window_not_the_scrollback() {
        assert_eq!(window_size(0, 9000, 119, 9029), Some(Size { cols: 120, rows: 30, width: 0, height: 0 }));
        assert_eq!(window_size(0, 0, -1, -1), None);
    }

    #[test]
    fn key_records_become_utf8() {
        assert_eq!(typed(&"\u{1b}[<0;5;6M".encode_utf16().collect::<Vec<_>>()), b"\x1b[<0;5;6M");
        assert_eq!(typed(&"é漢😀".encode_utf16().collect::<Vec<_>>()), "é漢😀".as_bytes());
        assert_eq!(typed(&[0, 0x11]), b"\x11");
        assert_eq!(typed(&[0xd83d, 0x61]), "\u{fffd}a".as_bytes());
        assert_eq!(typed(&[0xde00]), "\u{fffd}".as_bytes());
    }

    #[test]
    fn repeats_and_alt_codes_are_typed_and_releases_are_not() {
        let mut keys = Keys::new();
        keys.press(true, 0x41, u16::from(b'a'), 3);
        keys.press(false, 0x41, u16::from(b'a'), 1);
        keys.press(false, ALT_KEY, 0xe9, 1);
        let mut buffer = [0; 16];
        let count = keys.take(&mut buffer);
        assert_eq!(&buffer[..count], "aaaé".as_bytes());
        assert!(keys.is_empty());
    }

    #[test]
    fn a_full_buffer_never_splits_a_character() {
        let mut keys = Keys::new();
        for unit in "aé漢b".encode_utf16() {
            keys.press(true, 0, unit, 1);
        }
        let mut buffer = [0; 5];
        let mut pieces = Vec::new();
        while !keys.is_empty() {
            let count = keys.take(&mut buffer);
            pieces.push(String::from_utf8(buffer[..count].to_vec()).unwrap());
        }
        assert_eq!(pieces, ["aé", "漢b"]);
    }
}
