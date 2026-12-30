//! Cursor positions are UTF-8 byte offsets on extended grapheme boundaries.
use crate::room;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

#[derive(Default)]
pub struct Editor {
    pub text: String,
    cursor: usize,
}

impl Editor {
    pub fn insert(&mut self, s: &str) -> bool {
        if self.text.len() + s.len() > room::MESSAGE + 1 {
            return false;
        }
        self.text.insert_str(self.cursor, s);
        self.cursor += s.len();
        self.cursor = self
            .text
            .grapheme_indices(true)
            .map(|(i, _)| i)
            .find(|&i| i >= self.cursor)
            .unwrap_or(self.text.len());
        true
    }

    pub fn start(&mut self) {
        self.cursor = 0;
    }
    pub fn end(&mut self) {
        self.cursor = self.text.len();
    }
    pub fn clear(&mut self) {
        self.text.clear();
        self.cursor = 0;
    }
    pub fn left(&mut self) {
        self.cursor = self.text[..self.cursor]
            .grapheme_indices(true)
            .next_back()
            .map_or(0, |(i, _)| i);
    }
    pub fn right(&mut self) {
        self.cursor += self.text[self.cursor..]
            .graphemes(true)
            .next()
            .map_or(0, str::len);
    }
    pub fn backspace(&mut self) {
        let end = self.cursor;
        self.left();
        self.text.replace_range(self.cursor..end, "");
    }
    pub fn delete(&mut self) {
        let start = self.cursor;
        self.right();
        self.text.replace_range(start..self.cursor, "");
        self.cursor = start;
    }
    pub fn view(&self, width: usize) -> (&str, usize) {
        let mut start = self.cursor;
        let mut used = 0;
        for (i, g) in self.text[..self.cursor].grapheme_indices(true).rev() {
            let w = g.width();
            if used + w >= width {
                break;
            }
            start = i;
            used += w;
        }
        (&self.text[start..], used)
    }
}
