//! The address book: named goose addresses the person keeps in `contacts.json`, beside `settings.json`.
//! A convenience only: it never blocks or hides an address or a send. Nothing secret is in the file.

use std::path::Path;

use serde_json::{json, Value};

/// Most entries kept, and the longest name: the file stays small and the screens stay readable.
pub const MAX_CONTACTS: usize = 500;
pub const MAX_NAME: usize = 40;

#[derive(Clone, Debug, PartialEq)]
pub struct Contact {
    pub name: String,
    /// The goose1 form, as the wallet's own address check writes it.
    pub address: String,
}

#[derive(Clone, Default)]
pub struct Book {
    pub list: Vec<Contact>,
    /// True when `contacts.json` existed on disk at load time but could not be read or parsed;
    /// refusing to overwrite it prevents a transient read error from wiping the address book.
    pub unreadable: bool,
}

/// A name as typed, tidied: spaces at the ends and doubled spaces go; empty, too long or with control characters is refused.
pub fn clean_name(s: &str) -> Result<String, String> {
    let n = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if n.is_empty() {
        return Err("Give this address a name.".into());
    }
    if n.chars().count() > MAX_NAME {
        return Err(format!("A name is at most {MAX_NAME} characters."));
    }
    if n.chars().any(char::is_control) {
        return Err("A name is plain text.".into());
    }
    Ok(n)
}

impl Book {
    pub fn load(dir: &Path) -> Book {
        let path = dir.join("contacts.json");
        let t = match std::fs::read(&path) {
            Ok(t) if t.len() <= 1 << 20 => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Book::default(),
            _ => return Book { list: Vec::new(), unreadable: true },
        };
        let Ok(v) = serde_json::from_slice::<Value>(&t) else {
            return Book { list: Vec::new(), unreadable: true };
        };
        let Some(arr) = v.get("contacts").and_then(Value::as_array) else {
            return Book { list: Vec::new(), unreadable: true };
        };
        let mut list = Vec::with_capacity(arr.len().min(MAX_CONTACTS));
        let mut unreadable = false;
        for c in arr {
            let Some(name) = c.get("name").and_then(Value::as_str).and_then(|s| clean_name(s).ok()) else {
                unreadable = true;
                continue;
            };
            let Some(address) = c.get("address").and_then(Value::as_str) else {
                unreadable = true;
                continue;
            };
            list.push(Contact { name, address: address.to_string() });
        }
        // a hand-edited file may hold the same address twice: the first one stays, as `put` promises
        let mut seen = std::collections::HashSet::new();
        let mut deduped: Vec<Contact> = list.into_iter().filter(|c| seen.insert(c.address.clone())).collect();
        if deduped.len() > MAX_CONTACTS {
            unreadable = true;
            deduped.truncate(MAX_CONTACTS);
        }
        Book { list: deduped, unreadable }
    }

    pub fn save(&self, dir: &Path) -> Result<(), String> {
        if self.unreadable {
            return Err("the existing address book could not be read: not overwriting contacts.json".into());
        }
        let v = json!({"contacts": self.list.iter().map(|c| json!({"name": c.name, "address": c.address})).collect::<Vec<_>>()});
        goose_update::save(&dir.join("contacts.json"), (serde_json::to_string_pretty(&v).unwrap() + "\n").as_bytes())
    }

    /// Adds a contact, or (with `was`, the address it had) changes one in place. `address` must already be checked
    /// and written in the goose1 form. Two entries never share an address.
    pub fn put(&mut self, name: &str, address: &str, was: Option<&str>) -> Result<(), String> {
        let name = clean_name(name)?;
        let at = match was {
            Some(w) => Some(self.list.iter().position(|c| c.address == w).ok_or("That entry is no longer in the address book.")?),
            None => None,
        };
        if let Some(c) = self.list.iter().enumerate().find(|(i, c)| c.address == address && Some(*i) != at).map(|(_, c)| c) {
            return Err(format!("That address is already saved as {}.", c.name));
        }
        let c = Contact { name, address: address.to_string() };
        match at {
            Some(i) => self.list[i] = c,
            None => {
                if self.list.len() >= MAX_CONTACTS {
                    return Err(format!("The address book holds {MAX_CONTACTS} addresses. Delete one first."));
                }
                self.list.push(c);
            }
        }
        Ok(())
    }

    pub fn remove(&mut self, address: &str) -> Result<(), String> {
        let n = self.list.len();
        self.list.retain(|c| c.address != address);
        if self.list.len() == n {
            return Err("That entry is no longer in the address book.".into());
        }
        Ok(())
    }

    /// Newest last as saved; the screens sort by name.
    pub fn to_json(&self) -> Value {
        json!(self.list.iter().map(|c| json!({"name": c.name, "address": c.address})).collect::<Vec<_>>())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_tidied_and_checked() {
        assert_eq!(clean_name("  Mum   and Dad ").unwrap(), "Mum and Dad");
        assert!(clean_name("   ").is_err());
        assert!(clean_name(&"x".repeat(41)).is_err());
        assert!(clean_name("a\u{7}b").is_err());
    }

    #[test]
    fn add_edit_delete_and_no_duplicate_address() {
        let mut b = Book::default();
        b.put("Mum", "goose1aaa", None).unwrap();
        b.put("Pool", "goose1bbb", None).unwrap();
        assert!(b.put("Again", "goose1aaa", None).unwrap_err().contains("Mum"));
        b.put("Mother", "goose1ccc", Some("goose1aaa")).unwrap();
        assert_eq!(b.list[0], Contact { name: "Mother".into(), address: "goose1ccc".into() });
        // renaming in place keeps the address
        b.put("Pool 2", "goose1bbb", Some("goose1bbb")).unwrap();
        assert!(b.put("x", "goose1ddd", Some("goose1zzz")).is_err());
        b.remove("goose1bbb").unwrap();
        assert!(b.remove("goose1bbb").is_err());
        assert_eq!(b.list.len(), 1);
    }

    struct TempDir(std::path::PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let d = std::env::temp_dir().join(format!("goose-contacts-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            Self(d)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn the_book_survives_a_restart_and_ignores_a_broken_file() {
        let tmp = TempDir::new("restart");
        let d = &tmp.0;
        let mut b = Book::default();
        b.put("Mum", "goose1aaa", None).unwrap();
        b.save(d).unwrap();
        assert_eq!(Book::load(d).list, b.list);
        std::fs::write(
            d.join("contacts.json"),
            br#"{"contacts":[{"name":"A","address":"goose1x"},{"name":"B","address":"goose1x"},{"name":"C","address":"goose1y"}]}"#,
        )
        .unwrap();
        assert_eq!(Book::load(d).list.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["A", "C"]);
        std::fs::write(d.join("contacts.json"), b"not json").unwrap();
        let broken = Book::load(d);
        assert!(broken.list.is_empty());
        assert!(broken.unreadable, "unreadable existing file must be flagged");
        assert!(broken.save(d).is_err(), "saving an unreadable load must not overwrite contacts.json");
        assert_eq!(std::fs::read(d.join("contacts.json")).unwrap(), b"not json");
    }

    #[test]
    fn corrupt_shapes_truncation_and_clone_preserve_unreadable_guard() {
        let tmp = TempDir::new("guard");
        let d = &tmp.0;

        // 1. Non-array `contacts` field is flagged unreadable and never overwritten on save (even via clone).
        let non_array = br#"{"contacts": "unexpected"}"#;
        std::fs::write(d.join("contacts.json"), non_array).unwrap();
        let b = Book::load(d);
        assert!(b.unreadable && b.list.is_empty());
        let mut cloned = b.clone();
        assert!(cloned.unreadable, "clone must preserve unreadable flag");
        cloned.put("Alice", "goose1aaa", None).unwrap();
        assert!(cloned.save(d).is_err(), "cloned unreadable book must refuse save");
        assert_eq!(std::fs::read(d.join("contacts.json")).unwrap(), non_array);

        // 2. Partial malformed entry keeps valid entries readable in memory but still blocks overwriting disk.
        let partial = br#"{"contacts":[{"name":"Good","address":"goose1good"},{"name":"","address":"goose1bad"}]}"#;
        std::fs::write(d.join("contacts.json"), partial).unwrap();
        let bp = Book::load(d);
        assert_eq!(bp.list.len(), 1);
        assert_eq!(bp.list[0].name, "Good");
        assert!(bp.unreadable, "partial malformed file must refuse overwrite");
        assert!(bp.save(d).is_err());
        assert_eq!(std::fs::read(d.join("contacts.json")).unwrap(), partial);

        // 3. Over-cap file (> MAX_CONTACTS) truncates in memory and refuses silent overwrite on save.
        let entries: Vec<Value> = (0..=MAX_CONTACTS)
            .map(|i| json!({"name": format!("User {i}"), "address": format!("goose1addr{i}")}))
            .collect();
        let raw_many = serde_json::to_vec(&json!({"contacts": entries})).unwrap();
        std::fs::write(d.join("contacts.json"), &raw_many).unwrap();
        let bm = Book::load(d);
        assert_eq!(bm.list.len(), MAX_CONTACTS);
        assert!(bm.unreadable, "truncated over-cap book must refuse overwrite");
        assert!(bm.save(d).is_err());
        assert_eq!(std::fs::read(d.join("contacts.json")).unwrap(), raw_many);
    }
}
