// SPDX-License-Identifier: MIT
//! The catalog of downloadable images: a JSON document (schema 1) compiled into the app (`catalog/catalog.json`).
//! Nothing is fetched to build the list. Entries are checked strictly; anything that does not pass is dropped.

use crate::images::has_image_extension;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const BUNDLED: &str = include_str!("../../../catalog/catalog.json");
const SCHEMA: i64 = 1;
pub const USER_AGENT: &str = concat!("ZeroMount/", env!("CARGO_PKG_VERSION"));

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Category {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum EntryMode {
    Disk,
    Cdrom,
    /// Not an image to present: a file to carry to a computer on the files drive.
    File,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub id: String,
    pub name: String,
    pub version: String,
    pub category: String,
    pub arch: String,
    pub description: String,
    pub publisher: String,
    pub url: String,
    pub filename: String,
    pub size: u64,
    pub sha256: String,
    pub compression: Option<String>,
    pub unpacked_size: Option<u64>,
    pub mode: EntryMode,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Catalog {
    pub updated: String,
    pub categories: Vec<Category>,
    pub entries: Vec<Entry>,
}

fn suffix(compression: &str) -> Option<&'static str> {
    match compression {
        "xz" => Some(".xz"),
        "gz" => Some(".gz"),
        "bz2" => Some(".bz2"),
        "zip" => Some(".zip"),
        _ => None,
    }
}

impl Entry {
    /// Name of the file the entry produces once unpacked.
    pub fn final_filename(&self) -> String {
        match self.compression.as_deref().and_then(suffix) {
            Some(s) if self.filename.to_lowercase().ends_with(s) => self.filename[..self.filename.len() - s.len()].to_string(),
            _ => self.filename.clone(),
        }
    }

    /// Free bytes needed to download an entry and unpack it.
    pub fn space_needed(&self) -> u64 {
        if self.compression.is_none() {
            self.size
        } else {
            self.size + self.unpacked_size.unwrap_or(self.size * 5)
        }
    }
}

fn safe_filename(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty()
        && b.len() <= 201
        && b[0].is_ascii_alphanumeric()
        && b.iter().all(|c| c.is_ascii_alphanumeric() || b"._+-".contains(c))
}

fn text(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(str::to_owned)
}

fn parse_entry(v: &Value, categories: &[Category]) -> Option<Entry> {
    let compression = match v.get("compression") {
        None | Some(Value::Null) => None,
        Some(c) => {
            let c = c.as_str()?;
            suffix(c)?;
            Some(c.to_owned())
        }
    };
    let mode = match v.get("mode").and_then(Value::as_str).unwrap_or("disk") {
        "disk" => EntryMode::Disk,
        "cdrom" => EntryMode::Cdrom,
        "file" => EntryMode::File,
        _ => return None,
    };
    let e = Entry {
        id: text(v, "id")?,
        name: text(v, "name")?,
        version: text(v, "version").unwrap_or_default(),
        category: text(v, "category")?,
        arch: text(v, "arch").unwrap_or_default(),
        description: text(v, "description").unwrap_or_default(),
        publisher: text(v, "publisher").unwrap_or_default(),
        url: text(v, "url")?,
        filename: text(v, "filename")?,
        size: v.get("size").and_then(Value::as_u64).filter(|n| *n > 0)?,
        sha256: text(v, "sha256")?,
        unpacked_size: v.get("unpacked_size").and_then(Value::as_u64).filter(|n| *n > 0),
        compression,
        mode,
    };
    let ok = e.id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.') && !e.id.starts_with('.') && e.id.len() <= 80
        && categories.iter().any(|c| c.id == e.category)
        && e.url.starts_with("https://")
        && safe_filename(&e.filename)
        && e.sha256.len() == 64
        && e.sha256.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        && (e.mode == EntryMode::File || has_image_extension(&e.final_filename()));
    ok.then_some(e)
}

/// Checks a parsed document and keeps the entries the app can use safely.
pub fn parse(json: &str) -> Result<Catalog, String> {
    let v: Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
    if v.get("schema").and_then(Value::as_i64) != Some(SCHEMA) {
        return Err("unsupported catalog format".into());
    }
    let categories: Vec<Category> = v
        .get("categories")
        .and_then(Value::as_array)
        .ok_or("no categories")?
        .iter()
        .filter_map(|c| Some(Category { id: text(c, "id")?, name: text(c, "name")? }))
        .collect();
    let mut seen = std::collections::HashSet::new();
    let entries = v
        .get("images")
        .and_then(Value::as_array)
        .ok_or("no images")?
        .iter()
        .filter_map(|e| parse_entry(e, &categories))
        .filter(|e| seen.insert(e.id.clone()))
        .collect();
    Ok(Catalog { updated: text(&v, "updated").unwrap_or_default(), categories, entries })
}

impl Catalog {
    pub fn in_category<'a>(&'a self, id: &'a str) -> impl Iterator<Item = &'a Entry> {
        self.entries.iter().filter(move |e| e.category == id)
    }
}

pub fn bundled() -> Catalog {
    parse(BUNDLED).expect("the bundled catalog is valid")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(entry: &str) -> String {
        format!(r#"{{"schema":1,"updated":"2026-01-01","categories":[{{"id":"c","name":"C"}}],"images":[{entry}]}}"#)
    }
    const HASH: &str = "5d6288bc57f96f6231719830457582c846a2291985201c36a9a7d1216978b00f";

    fn entry(extra: &str) -> String {
        format!(
            r#"{{"id":"a","name":"A","category":"c","url":"https://x.org/a.iso","filename":"a.iso","size":10,"sha256":"{HASH}"{extra}}}"#
        )
    }

    #[test]
    fn bundled_catalog_is_complete_and_valid() {
        let raw: Value = serde_json::from_str(BUNDLED).unwrap();
        let declared = raw["images"].as_array().unwrap().len();
        let c = bundled();
        assert_eq!(c.entries.len(), declared, "every bundled entry passes the checks");
        assert!(c.entries.len() >= 100);
        let ids: Vec<_> = c.entries.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(&ids[..3], ["omarchy-x86", "omarchy-arm", "omarchy-mac"]);
        assert_eq!(c.entries[2].mode, EntryMode::File);
        assert_eq!(c.entries[0].final_filename(), "omarchy-4.5.0-x86.iso");
        let mut sorted = ids.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), ids.len(), "ids are unique");
        assert!(c.categories.iter().all(|k| c.in_category(&k.id).count() > 0), "no empty category");
        assert!(c.entries.iter().all(|e| e.url.starts_with("https://")));
    }

    #[test]
    fn accepts_a_good_entry_and_drops_bad_ones() {
        assert_eq!(parse(&doc(&entry(""))).unwrap().entries.len(), 1);
        let bad = [
            entry("").replace("https://", "http://"),
            entry("").replace("a.iso\",\"size", "../a.iso\",\"size"),
            entry("").replace(HASH, "ZZ"),
            entry("").replace("\"c\"", "\"nope\""),
            entry(r#","compression":"rar""#),
            entry(r#","mode":"weird""#),
            entry("").replace("\"filename\":\"a.iso\"", "\"filename\":\"a.exe\""),
            entry("").replace("\"size\":10", "\"size\":0"),
        ];
        for b in bad {
            assert!(parse(&doc(&b)).unwrap().entries.is_empty(), "{b}");
        }
        assert!(parse(r#"{"schema":2,"categories":[],"images":[]}"#).is_err());
        assert!(parse("nope").is_err());
    }

    #[test]
    fn compressed_entries_name_and_space() {
        let c = parse(&doc(&entry(r#","compression":"xz","unpacked_size":50"#).replace("a.iso\",\"size", "a.iso.xz\",\"size"))).unwrap();
        let e = &c.entries[0];
        assert_eq!(e.final_filename(), "a.iso");
        assert_eq!(e.space_needed(), 60);
    }
}
