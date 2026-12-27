//! One UTF-8 buffer per index. Rows and the lookup table store only IDs.
//! Offsets always refer to whole strings appended here, never snapshot input.
use super::{Row, invalid, mask, safe_name};
use hashbrown::HashTable;
use pinyin::ToPinyin;
use std::{
    borrow::Cow,
    hash::{BuildHasher, RandomState},
    io,
};

#[derive(Default)]
pub(super) struct Names {
    text: String,
    entries: Vec<Offsets>,
    ids: HashTable<u32>,
    hash: RandomState,
}

struct Offsets {
    start: u32,
    raw_end: u32,
    folded_end: u32,
    end: u32,
    bits: u64,
}

pub(super) struct Name<'a> {
    offsets: &'a Offsets,
    text: &'a str,
}

impl Offsets {
    fn raw<'a>(&self, text: &'a str) -> &'a str {
        &text[self.start as usize..self.raw_end as usize]
    }
}

// Most candidates fail the bit mask. Only form the UTF-8 slices actually
// needed by the current query.
impl Name<'_> {
    pub fn bits(&self) -> u64 {
        self.offsets.bits
    }
    pub fn raw(&self) -> &str {
        self.offsets.raw(self.text)
    }
    pub fn lower(&self) -> &str {
        let o = self.offsets;
        if o.folded_end == o.raw_end {
            self.raw()
        } else {
            &self.text[o.raw_end as usize..o.folded_end as usize]
        }
    }
    pub fn spell(&self) -> Option<&str> {
        let o = self.offsets;
        (o.end != o.folded_end).then(|| &self.text[o.folded_end as usize..o.end as usize])
    }
}

fn spelling(lower: &str) -> String {
    if lower.is_ascii() || !lower.chars().any(|c| c.to_pinyin().is_some()) {
        return String::new();
    }
    let mut full = String::new();
    let mut initials = String::new();
    for c in lower.chars() {
        if let Some(py) = c.to_pinyin() {
            full.push_str(py.plain());
            initials.push_str(&py.plain()[..1]);
        } else {
            full.push(c);
            initials.push(c);
        }
    }
    full.push('\0');
    full.push_str(&initials);
    full
}

impl Names {
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn iter(&self) -> impl Iterator<Item = Name<'_>> {
        self.entries.iter().map(|offsets| Name {
            offsets,
            text: &self.text,
        })
    }

    pub fn raw(&self, id: u32) -> &str {
        self.entries[id as usize].raw(&self.text)
    }

    pub fn id(&self, raw: &str) -> Option<u32> {
        self.find(self.hash.hash_one(raw), raw)
    }

    fn find(&self, hash: u64, raw: &str) -> Option<u32> {
        self.ids.find(hash, |&id| self.raw(id) == raw).copied()
    }

    pub fn intern(&mut self, raw: &str, remaining: usize) -> io::Result<(u32, usize)> {
        let hash = self.hash.hash_one(raw);
        if let Some(id) = self.find(hash, raw) {
            return Ok((id, 0));
        }
        if !safe_name(raw) {
            return Err(invalid());
        }
        let oom = io::ErrorKind::OutOfMemory;
        if self.len() >= Row::DIRECTORY as usize {
            return Err(oom.into());
        }
        let lower = if raw.bytes().all(|b| b.is_ascii() && !b.is_ascii_uppercase()) {
            Cow::Borrowed(raw)
        } else {
            Cow::Owned(raw.to_lowercase())
        };
        let spell = spelling(&lower);
        let folded = if lower == raw { "" } else { &lower };
        // Keep the old charge for the 1 GiB catalogue budget, including slack.
        let bytes = raw.len() + folded.len() + spell.len();
        let charge = 160 + bytes;
        if charge > remaining {
            return Err(oom.into());
        }
        let start = self.text.len();
        let end = u32::try_from(start + bytes).map_err(|_| oom)?;
        let entry = Offsets {
            start: start as u32,
            raw_end: (start + raw.len()) as u32,
            folded_end: end - spell.len() as u32,
            end,
            bits: mask(&lower) | mask(&spell),
        };
        // Reserve everything before publishing the new ID. A failed allocation
        // must leave no partial name or dictionary entry for a retry.
        self.text.try_reserve(bytes).map_err(|_| oom)?;
        self.entries.try_reserve(1).map_err(|_| oom)?;
        let rehash = |&id: &u32| {
            self.hash
                .hash_one(self.entries[id as usize].raw(&self.text))
        };
        self.ids.try_reserve(1, rehash).map_err(|_| oom)?;
        let id = self.len() as u32;
        self.ids.insert_unique(hash, id, rehash);
        self.text.push_str(raw);
        self.text.push_str(folded);
        self.text.push_str(&spell);
        self.entries.push(entry);
        Ok((id, charge))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_original_case_and_pinyin_through_growth_and_failed_insertions() {
        let mut names = Names::default();
        let (first, charge) = names.intern("年度报告-İ.TXT", 4096).unwrap();
        assert_eq!(names.intern("年度报告-İ.TXT", 0).unwrap(), (first, 0));
        assert!(names.intern("年度报告-İ.TxT", charge - 1).is_err());
        assert_eq!(names.id("年度报告-İ.TxT"), None);
        assert!(names.intern("../before", 4096).is_err());
        assert_eq!(names.len(), 1);
        for i in 0..8192 {
            let (id, _) = names.intern(&format!("source-{i}.ts"), 4096).unwrap();
            assert_eq!(id as usize, i + 1);
        }
        let view = names.iter().next().unwrap();
        assert_eq!(view.raw(), "年度报告-İ.TXT");
        assert_eq!(view.lower(), "年度报告-i\u{307}.txt");
        assert!(view.spell().unwrap().starts_with("niandubaogao"));
        assert_eq!(names.id(view.raw()), Some(first));
        assert_eq!(names.id("source-4096.ts"), Some(4097));
        assert_eq!(names.find(names.hash.hash_one(view.raw()), "another"), None);
    }
}
