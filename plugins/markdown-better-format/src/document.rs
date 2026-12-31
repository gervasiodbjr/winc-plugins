//! The text of a file and its blocks. An edit replaces the range of one block and nothing else.

use crate::blocks::{self, Kind};
use std::ops::Range;

const BOM: &str = "\u{feff}";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    pub id: u64,
    pub range: Range<usize>,
    pub kind: Kind,
}

#[derive(Debug)]
pub struct Document {
    text: String,
    saved: String,
    bom: bool,
    crlf: bool,
    blocks: Vec<Block>,
    pub definitions: String,
    next: u64,
}

impl Document {
    /// `first` is the first block id to use. `None` when the bytes are not UTF-8.
    pub fn new(bytes: Vec<u8>, first: u64) -> Option<Self> {
        let mut text = String::from_utf8(bytes).ok()?;
        let bom = text.starts_with(BOM);
        if bom {
            text.drain(..BOM.len());
        }
        let mut doc = Self {
            saved: text.clone(),
            crlf: text.contains("\r\n"),
            text,
            bom,
            blocks: Vec::new(),
            definitions: String::new(),
            next: first,
        };
        doc.reparse();
        Some(doc)
    }

    pub fn next_id(&self) -> u64 {
        self.next
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn dirty(&self) -> bool {
        self.text != self.saved
    }

    pub fn mark_saved(&mut self) {
        self.saved.clone_from(&self.text);
    }

    pub fn bytes(&self) -> Vec<u8> {
        let bom = if self.bom { BOM } else { "" };
        [bom.as_bytes(), self.text.as_bytes()].concat()
    }

    pub fn blocks(&self) -> &[Block] {
        &self.blocks
    }

    pub fn block(&self, id: u64) -> Option<&Block> {
        self.blocks.iter().find(|b| b.id == id)
    }

    pub fn source(&self, block: &Block) -> &str {
        &self.text[block.range.clone()]
    }

    /// The source with `\n` line ends, the form Winc's fields use.
    pub fn field(&self, block: &Block) -> String {
        self.source(block).replace("\r\n", "\n")
    }

    /// Replaces the source of a block. Does nothing when the text is the same.
    pub fn edit(&mut self, id: u64, value: &str) {
        let Some(at) = self.blocks.iter().position(|b| b.id == id) else {
            return;
        };
        if self.field(&self.blocks[at]) == value {
            return;
        }
        let value = if self.crlf {
            value.replace("\r\n", "\n").replace('\n', "\r\n")
        } else {
            value.to_owned()
        };
        let old = self.blocks[at].range.clone();
        self.text.replace_range(old.clone(), &value);
        self.blocks[at].range.end = old.start + value.len();
        for block in &mut self.blocks[at + 1..] {
            block.range.start = block.range.start - old.end + old.start + value.len();
            block.range.end = block.range.end - old.end + old.start + value.len();
        }
    }

    /// Finds the blocks again. Blocks before and after a change keep their ids.
    /// Returns whether the list of blocks changed.
    pub fn reparse(&mut self) -> bool {
        let mut found = blocks::split(&self.text);
        if found.is_empty() {
            found.push((self.text.len()..self.text.len(), Kind::Markdown));
        }
        let definitions = blocks::definitions(&self.text);
        let moved = definitions != self.definitions;
        self.definitions = definitions;
        let same =
            |old: &Block, new: &(Range<usize>, Kind)| old.range == new.0 && old.kind == new.1;
        let old = std::mem::take(&mut self.blocks);
        let shared = old.len().min(found.len());
        let head = (0..shared)
            .take_while(|&i| same(&old[i], &found[i]))
            .count();
        let tail = (0..shared - head)
            .take_while(|&i| same(&old[old.len() - 1 - i], &found[found.len() - 1 - i]))
            .count();
        let changed = moved || old.len() != found.len() || head + tail != old.len();
        let count = found.len();
        for (i, (range, kind)) in found.into_iter().enumerate() {
            let id = if i < head {
                old[i].id
            } else if i >= count - tail {
                old[old.len() - (count - i)].id
            } else {
                self.next += 1;
                self.next
            };
            self.blocks.push(Block { id, range, kind });
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(text: &str) -> Document {
        Document::new(text.as_bytes().to_vec(), 0).unwrap()
    }

    #[test]
    fn unedited_bytes_survive() {
        for text in [
            "",
            "\n\n",
            "\u{feff}# a\r\n\r\n\r\nb\n\n\n",
            "a  \n\n\n\tb\n \n",
        ] {
            let mut d = doc(text);
            let id = d.blocks()[0].id;
            let same = d.field(&d.blocks()[0]);
            d.edit(id, &same);
            d.reparse();
            assert!(!d.dirty());
            assert_eq!(d.bytes(), text.as_bytes());
        }
    }

    #[test]
    fn an_edit_touches_only_its_block() {
        let mut d = doc("# a\r\n\r\n\r\num\r\n\r\n\r\n\r\nfim  \r\n");
        let ids: Vec<_> = d.blocks().iter().map(|b| b.id).collect();
        d.edit(ids[1], "ação\nnova");
        assert_eq!(d.source(&d.blocks()[2]), "fim");
        assert_eq!(
            d.bytes(),
            "# a\r\n\r\n\r\nação\r\nnova\r\n\r\n\r\n\r\nfim  \r\n".as_bytes()
        );
        assert!(!d.reparse());
        d.edit(ids[1], "x\n\ny");
        assert!(d.reparse());
        assert_eq!(d.blocks().len(), 4);
        assert_eq!((d.blocks()[0].id, d.blocks()[3].id), (ids[0], ids[2]));
        d.edit(ids[2], "FIM");
        assert!(d.text().ends_with("FIM  \r\n"));
    }

    #[test]
    fn undoing_by_hand_is_clean_again() {
        let mut d = doc("a\n\nb");
        let id = d.blocks()[0].id;
        d.edit(id, "ab");
        assert!(d.dirty());
        d.edit(id, "a");
        assert!(!d.dirty());
    }

    #[test]
    fn an_empty_file_can_be_written() {
        let mut d = doc("");
        let id = d.blocks()[0].id;
        d.edit(id, "olá");
        assert_eq!(d.bytes(), "olá".as_bytes());
        assert!(Document::new(vec![0xff, 0xfe], 0).is_none());
    }
}
