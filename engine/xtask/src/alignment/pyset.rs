//! CPython 3.12+ set iteration order for sets of small int tuples.
//! A port that iterates a Python set and sums floats in that order must
//! visit keys in the same order to give the same bits.

const XXPRIME_1: u64 = 11400714785074694791;
const XXPRIME_2: u64 = 14029467366897019727;
const XXPRIME_5: u64 = 2870177450012600261;
const LINEAR_PROBES: usize = 9;
const PERTURB_SHIFT: u32 = 5;
const MINSIZE: usize = 8;

/// hash(int) for values well inside the 61-bit modulus.
fn int_hash(v: i64) -> u64 {
    let modulus: i64 = (1 << 61) - 1;
    let mut h = v.abs() % modulus;
    if v < 0 {
        h = -h;
    }
    if h == -1 {
        h = -2;
    }
    h as u64
}

/// hash(tuple_of_ints) (xxHash based, 64-bit build).
pub fn tuple_hash(items: &[i64]) -> u64 {
    let mut acc = XXPRIME_5;
    for &v in items {
        let lane = int_hash(v);
        acc = acc.wrapping_add(lane.wrapping_mul(XXPRIME_2));
        acc = acc.rotate_left(31);
        acc = acc.wrapping_mul(XXPRIME_1);
    }
    acc = acc.wrapping_add((items.len() as u64) ^ (XXPRIME_5 ^ 3527539));
    if acc == u64::MAX {
        return 1546275796;
    }
    acc
}

/// Open addressing table laid out like CPython's setobject.c (no deletes).
#[derive(Clone)]
pub struct PySet<K: Clone + PartialEq> {
    table: Vec<Option<(u64, K)>>,
    fill: usize,
}

impl<K: Clone + PartialEq> Default for PySet<K> {
    fn default() -> Self {
        Self::new()
    }
}

impl<K: Clone + PartialEq> PySet<K> {
    pub fn new() -> Self {
        PySet {
            table: vec![None; MINSIZE],
            fill: 0,
        }
    }

    fn mask(&self) -> usize {
        self.table.len() - 1
    }

    fn insert_clean(table: &mut [Option<(u64, K)>], hash: u64, key: K) {
        let mask = table.len() - 1;
        let mut perturb = hash;
        let mut i = (hash as usize) & mask;
        loop {
            if table[i].is_none() {
                table[i] = Some((hash, key));
                return;
            }
            if i + LINEAR_PROBES <= mask {
                for j in 1..=LINEAR_PROBES {
                    if table[i + j].is_none() {
                        table[i + j] = Some((hash, key));
                        return;
                    }
                }
            }
            perturb >>= PERTURB_SHIFT;
            i = (i
                .wrapping_mul(5)
                .wrapping_add(1)
                .wrapping_add(perturb as usize))
                & mask;
        }
    }

    fn resize(&mut self, minused: usize) {
        let mut newsize = MINSIZE;
        while newsize <= minused {
            newsize <<= 1;
        }
        let old = std::mem::replace(&mut self.table, vec![None; newsize]);
        for (h, k) in old.into_iter().flatten() {
            Self::insert_clean(&mut self.table, h, k);
        }
    }

    /// set_add_entry: insert unless an equal key is present.
    pub fn add(&mut self, hash: u64, key: K) {
        let mask = self.mask();
        let mut i = (hash as usize) & mask;
        let mut perturb = hash;
        loop {
            let probes = if i + LINEAR_PROBES <= mask {
                LINEAR_PROBES
            } else {
                0
            };
            for j in 0..=probes {
                match &self.table[i + j] {
                    None => {
                        self.table[i + j] = Some((hash, key));
                        self.fill += 1;
                        if self.fill * 5 >= mask * 3 {
                            let used = self.fill;
                            self.resize(if used > 50000 { used * 2 } else { used * 4 });
                        }
                        return;
                    }
                    Some((h, k)) => {
                        if *h == hash && *k == key {
                            return;
                        }
                    }
                }
            }
            perturb >>= PERTURB_SHIFT;
            i = (i
                .wrapping_mul(5)
                .wrapping_add(1)
                .wrapping_add(perturb as usize))
                & mask;
        }
    }

    /// set(dict) or set.update(dict): one resize, then adds in dict order.
    pub fn update_from_dict(&mut self, items: impl ExactSizeIterator<Item = (u64, K)>) {
        let n = items.len();
        if (self.fill + n) * 5 >= self.mask() * 3 {
            self.resize((self.fill + n) * 2);
        }
        for (h, k) in items {
            self.add(h, k);
        }
    }

    /// set_merge: self |= other.
    pub fn merge(&mut self, other: &PySet<K>) {
        if other.fill == 0 {
            return;
        }
        if (self.fill + other.fill) * 5 >= self.mask() * 3 {
            self.resize((self.fill + other.fill) * 2);
        }
        if self.fill == 0 && self.mask() == other.mask() {
            self.table = other.table.clone();
            self.fill = other.fill;
            return;
        }
        if self.fill == 0 {
            for (h, k) in other.table.iter().flatten() {
                Self::insert_clean(&mut self.table, *h, k.clone());
            }
            self.fill = other.fill;
            return;
        }
        for (h, k) in other.table.iter().flatten() {
            self.add(*h, k.clone());
        }
    }

    /// a | b: copy of a, then merge b.
    pub fn union(&self, other: &PySet<K>) -> PySet<K> {
        let mut out = PySet::new();
        out.merge(self);
        out.merge(other);
        out
    }

    /// Keys in CPython iteration order.
    pub fn iter(&self) -> impl Iterator<Item = &K> {
        self.table.iter().flatten().map(|(_, k)| k)
    }
}
