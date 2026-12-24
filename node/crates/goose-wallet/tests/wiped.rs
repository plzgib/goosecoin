//! Making a key and reading or writing its 24 words leaves no copy of them in memory that was given back.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

use goose_wallet::{keys::Keys, words};

const SECRET: [u8; 32] = [0x39; 32];
/// The first of its words.
const WORD: &[u8] = b"decrease";

static LEFT: AtomicUsize = AtomicUsize::new(0);

/// Looks at every block of memory as it is given back. (A block that grows is given back too, by `realloc`'s own way.)
struct Looking;
unsafe impl GlobalAlloc for Looking {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        System.alloc_zeroed(l)
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        let b = std::slice::from_raw_parts(p, l.size());
        if b.windows(32).any(|w| w == SECRET) || b.windows(WORD.len()).any(|w| w == WORD) {
            LEFT.fetch_add(1, Ordering::SeqCst);
        }
        System.dealloc(p, l)
    }
}
#[global_allocator]
static MEMORY: Looking = Looking;

#[test]
fn the_words_and_the_secret_are_wiped() {
    let left = || LEFT.swap(0, Ordering::SeqCst);
    drop(SECRET.to_vec());
    assert_eq!(left(), 1, "the look itself works");
    let w = words::to_words(&SECRET);
    assert!(w.as_bytes().starts_with(WORD));
    assert_eq!(left(), 0, "writing the words");
    assert_eq!(*words::from_words(&w).unwrap(), SECRET);
    assert_eq!(left(), 0, "reading the words");
    let longer = format!("{} \u{130}", *w);   // a letter whose small form is longer
    left();
    assert!(words::from_words(&longer).is_err());
    assert_eq!(left(), 0, "reading words that are longer in small letters");
    drop(Keys::from_secret(&SECRET));
    assert_eq!(left(), 0, "making the key");
    drop(w);
    assert_eq!(left(), 0, "giving the words back");
}
