//! What is kept of side branches (07 §2), from chain3/goosenode/side.py: the headers and bodies
//! that are not on the node's chain, as a bounded set. The leaf with the least chain work goes
//! first; a leaf is a block that no kept block builds on. Never a block of the best chain.

use std::collections::HashSet;

use goose_rules::bigint::U512;
use indexmap::IndexMap;

use crate::store::Id;

pub struct SideEntry {
    pub parent: Id,
    pub work: U512,
    pub size: u64,
}

#[derive(Default)]
pub struct SideSet {
    /// insertion order = the order the node took them
    pub items: IndexMap<Id, SideEntry>,
    pub size: u64,
}

impl SideSet {
    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn contains(&self, bid: &Id) -> bool {
        self.items.contains_key(bid)
    }

    pub fn add(&mut self, bid: Id, parent: Id, work: U512, size: u64) {
        if let Some(old) = self.items.get_mut(&bid) {
            self.size = self.size + size - old.size;
            old.size = size;
            return;
        }
        self.items.insert(bid, SideEntry { parent, work, size });
        self.size += size;
    }

    pub fn set_size(&mut self, bid: &Id, size: u64) {
        if let Some(e) = self.items.get_mut(bid) {
            self.size = self.size + size - e.size;
            e.size = size;
        }
    }

    pub fn remove(&mut self, bid: &Id) {
        if let Some(e) = self.items.shift_remove(bid) {
            self.size -= e.size;
        }
    }

    pub fn over(&self, max_blocks: usize, max_bytes: u64) -> bool {
        self.items.len() > max_blocks || self.size > max_bytes
    }

    /// The leaf with the least chain work (of equal work the one taken last), not one of `skip`.
    pub fn weakest_leaf(&self, skip: &HashSet<Id>) -> Option<Id> {
        let parents: HashSet<Id> = self.items.values().map(|e| e.parent).collect();
        let mut best: Option<(Id, &U512, usize)> = None;
        for (n, (bid, e)) in self.items.iter().enumerate() {
            if parents.contains(bid) || skip.contains(bid) {
                continue;
            }
            // key (work, -n): smaller work first, of equal work the larger n
            let better = match &best {
                None => true,
                Some((_, w, bn)) => e.work < **w || (e.work == **w && n > *bn),
            };
            if better {
                best = Some((*bid, &e.work, n));
            }
        }
        best.map(|b| b.0)
    }

    /// The id with the most chain work (of equal work the one taken first).
    pub fn heaviest(&self) -> Option<Id> {
        let mut best: Option<(Id, &U512)> = None;
        for (bid, e) in &self.items {
            if best.is_none_or(|(_, w)| e.work > *w) {
                best = Some((*bid, &e.work));
            }
        }
        best.map(|b| b.0)
    }

    pub fn work(&self, bid: &Id) -> Option<U512> {
        self.items.get(bid).map(|e| e.work)
    }

    /// `bid` and its ancestors as far as they are kept here.
    pub fn chain_down(&self, mut bid: Id) -> HashSet<Id> {
        let mut out = HashSet::new();
        while let Some(e) = self.items.get(&bid) {
            if !out.insert(bid) {
                break;
            }
            bid = e.parent;
        }
        out
    }

    /// `bid` and its ancestors as far as they are kept here, oldest (lowest height) first.
    pub fn chain_up(&self, mut bid: Id) -> Vec<Id> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        while let Some(e) = self.items.get(&bid) {
            if !seen.insert(bid) {
                break;
            }
            out.push(bid);
            bid = e.parent;
        }
        out.reverse();
        out
    }
}
