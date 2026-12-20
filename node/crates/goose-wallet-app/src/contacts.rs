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

#[derive(Default)]
pub struct Book {
    pub list: Vec<Contact>,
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

/// The words for a file that cannot be read, in the form the language packs have ("cannot read {*}: {*}").
fn cannot_read(e: std::io::Error) -> String {
    format!("cannot read contacts.json: {e}")
}

impl Book {
    /// The book as the file holds it, for show: a file that cannot be read is an empty book.
    pub fn load(dir: &Path) -> Book {
        Book::read(dir).ok().flatten().map(|r| r.0).unwrap_or_default()
    }

    /// Reads `contacts.json`. `None` is a missing file. A file that cannot be read for now (held by
    /// another program, say) is an `Err` in plain words. A file that is too big, not JSON, or has lines that are left
    /// out (not an entry, or past the cap; a repeated address does not count) gives what could be read (nothing, when
    /// it is too big or not JSON) and `false`:
    /// the file holds more than the book, so a caller that writes the book back copies the file aside first.
    pub fn read(dir: &Path) -> Result<Option<(Book, bool)>, String> {
        let t = match std::fs::read(dir.join("contacts.json")) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(cannot_read(e)),
        };
        if t.len() > 1 << 20 {
            return Ok(Some((Book::default(), false)));
        }
        let v: Value = serde_json::from_slice(&t).unwrap_or(Value::Null);
        let Some(lines) = v.get("contacts").and_then(Value::as_array) else {
            return Ok(Some((Book::default(), false)));
        };
        let mut whole = true;
        let mut list: Vec<Contact> = Vec::new();
        for c in lines {
            let name = c.get("name").and_then(Value::as_str).and_then(|n| clean_name(n).ok());
            match (name, c.get("address").and_then(Value::as_str)) {
                (Some(name), Some(address)) => {
                    // a hand-edited file may hold the same address twice: the first one stays, as `put` promises
                    if list.iter().any(|x| x.address == address) {
                        continue;
                    }
                    if list.len() >= MAX_CONTACTS {
                        whole = false;
                        continue;
                    }
                    list.push(Contact { name, address: address.to_string() });
                }
                _ => whole = false,
            }
        }
        Ok(Some((Book { list }, whole)))
    }

    /// The book a change starts from, out of one `read`: what the file holds. When the file was missing or was not
    /// read whole, and the wallet still holds a good book from an earlier read (`held`), that book stays and the
    /// readable entries of the file that it lacks are added, so a file that is cut, emptied or removed for a moment
    /// loses nobody the wallet held. Only the read says whether the file was missing: a second look at the disk could find it back.
    /// The flag says whether the file held more than the book (it is then copied aside before a save).
    pub fn base(held: &Book, read: Option<(Book, bool)>) -> (Book, bool) {
        let missing = read.is_none();
        let (file, whole) = read.unwrap_or((Book::default(), true));
        if (whole && !missing) || held.list.is_empty() {
            return (file, whole);
        }
        let mut book = Book { list: held.list.clone() };
        for c in file.list {
            if book.list.len() < MAX_CONTACTS && !book.list.iter().any(|x| x.address == c.address) {
                book.list.push(c);
            }
        }
        (book, whole)
    }

    /// Copies `contacts.json` to `contacts.json.damaged-<seconds>` beside it (synced and checked), so that a save
    /// that leaves lines out never loses them. A copy with the same bytes from an earlier try, under any name, is
    /// used again. Returns the copy's file name.
    pub fn keep_copy(dir: &Path) -> Result<String, String> {
        let bytes = std::fs::read(dir.join("contacts.json")).map_err(cannot_read)?;
        for f in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let f = f.file_name().to_string_lossy().to_string();
            if f.starts_with("contacts.json.damaged-") && std::fs::read(dir.join(&f)).is_ok_and(|b| b == bytes) {
                return Ok(f);
            }
        }
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let mut name = format!("contacts.json.damaged-{t}");
        let mut k = 0;
        // other bytes copied in this second keep their name
        while dir.join(&name).exists() {
            k += 1;
            name = format!("contacts.json.damaged-{t}-{k}");
        }
        goose_update::save(&dir.join(&name), &bytes)?;
        Ok(name)
    }

    pub fn save(&self, dir: &Path) -> Result<(), String> {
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

    #[test]
    fn the_book_survives_a_restart_and_ignores_a_broken_file() {
        let d = std::env::temp_dir().join(format!("goose-contacts-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let mut b = Book::default();
        b.put("Mum", "goose1aaa", None).unwrap();
        b.save(&d).unwrap();
        assert_eq!(Book::load(&d).list, b.list);
        std::fs::write(
            d.join("contacts.json"),
            br#"{"contacts":[{"name":"A","address":"goose1x"},{"name":"B","address":"goose1x"},{"name":"C","address":"goose1y"}]}"#,
        )
        .unwrap();
        assert_eq!(Book::load(&d).list.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["A", "C"]);
        std::fs::write(d.join("contacts.json"), b"not json").unwrap();
        assert!(Book::load(&d).list.is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn read_says_whether_the_file_held_more_than_the_book() {
        let d = std::env::temp_dir().join(format!("goose-contacts-read-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let put = |t: &str| std::fs::write(d.join("contacts.json"), t).unwrap();
        // no file
        assert!(Book::read(&d).unwrap().is_none());
        // a repeated address is not a lost line
        put(r#"{"contacts":[{"name":"A","address":"goose1x"},{"name":"B","address":"goose1x"}]}"#);
        let (b, whole) = Book::read(&d).unwrap().unwrap();
        assert!(whole && b.list.len() == 1);
        // a bad line, a name that is refused, or a file that is not a book: what can be read, and not whole
        put(r#"{"contacts":[{"name":"A","address":"goose1x"},{"name":"B"},{"name":" ","address":"goose1y"}]}"#);
        let (b, whole) = Book::read(&d).unwrap().unwrap();
        assert!(!whole && b.list.len() == 1);
        for t in ["not json", "{}", "[]"] {
            put(t);
            let (b, whole) = Book::read(&d).unwrap().unwrap();
            assert!(!whole && b.list.is_empty(), "{t}");
        }
        // past the cap
        let many: Vec<String> = (0..=MAX_CONTACTS).map(|i| format!(r#"{{"name":"n","address":"goose1{i}"}}"#)).collect();
        put(&format!(r#"{{"contacts":[{}]}}"#, many.join(",")));
        let (b, whole) = Book::read(&d).unwrap().unwrap();
        assert!(!whole && b.list.len() == MAX_CONTACTS);
        // too big
        put(&" ".repeat((1 << 20) + 1));
        assert!(!Book::read(&d).unwrap().unwrap().1);
        // a file that cannot be read is an error, never an empty book
        std::fs::remove_file(d.join("contacts.json")).unwrap();
        std::fs::create_dir(d.join("contacts.json")).unwrap();
        assert!(Book::read(&d).err().unwrap().starts_with("cannot read contacts.json: "));
        assert!(Book::load(&d).list.is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_file_that_is_back_right_after_the_read_does_not_empty_the_held_book() {
        let d = std::env::temp_dir().join(format!("goose-contacts-back-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let file = r#"{"contacts":[{"name":"Mum","address":"goose1x"},{"name":"Dad","address":"goose1y"}]}"#;
        std::fs::write(d.join("contacts.json"), file).unwrap();
        let held = Book::load(&d);
        // away at the read, back before the book is worked out
        std::fs::rename(d.join("contacts.json"), d.join("away")).unwrap();
        let read = Book::read(&d).unwrap();
        std::fs::rename(d.join("away"), d.join("contacts.json")).unwrap();
        let (b, whole) = Book::base(&held, read);
        assert!(whole && b.list == held.list && b.list.len() == 2);
        // a whole file that holds nobody is a real answer: it wins over the held book
        std::fs::write(d.join("contacts.json"), r#"{"contacts":[]}"#).unwrap();
        let (b, whole) = Book::base(&held, Book::read(&d).unwrap());
        assert!(whole && b.list.is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn keep_copy_checks_the_copy_and_does_not_repeat_it() {
        let d = std::env::temp_dir().join(format!("goose-contacts-copy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("contacts.json"), b"one").unwrap();
        let a = Book::keep_copy(&d).unwrap();
        assert!(a.starts_with("contacts.json.damaged-"));
        assert_eq!(std::fs::read(d.join(&a)).unwrap(), b"one");
        assert_eq!(Book::keep_copy(&d).unwrap(), a, "the same bytes are copied once");
        // a copy from an earlier second, under any name, is found too: a save that is tried again adds no file
        std::fs::rename(d.join(&a), d.join("contacts.json.damaged-1-3")).unwrap();
        std::fs::write(d.join("contacts.json.damaged-2"), b"other").unwrap();
        assert_eq!(Book::keep_copy(&d).unwrap(), "contacts.json.damaged-1-3");
        let copies = std::fs::read_dir(&d).unwrap().filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().contains("damaged"));
        assert_eq!(copies.count(), 2, "no new copy");
        let a = "contacts.json.damaged-1-3";
        std::fs::write(d.join("contacts.json"), b"two").unwrap();
        let b = Book::keep_copy(&d).unwrap();
        assert_ne!(a, b);
        assert_eq!(std::fs::read(d.join(&a)).unwrap(), b"one", "an older copy is never written over");
        std::fs::remove_file(d.join("contacts.json")).unwrap();
        assert!(Book::keep_copy(&d).unwrap_err().starts_with("cannot read contacts.json: "));
        let _ = std::fs::remove_dir_all(&d);
    }
}
