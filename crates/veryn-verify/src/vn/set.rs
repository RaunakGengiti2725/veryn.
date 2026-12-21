//! A set of value ids as bits. Ids are small and dense, and the walks over what a value may
//! be join many sets that are nearly equal.

use super::ValueId;

/// The last word is never zero, so equal sets have equal words.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Values(Vec<u64>);

impl Values {
    pub fn insert(&mut self, value: ValueId) -> bool {
        let (word, bit) = (value.index() / 64, 1 << (value.index() % 64));
        if self.0.len() <= word {
            self.0.resize(word + 1, 0);
        }
        let new = self.0[word] & bit == 0;
        self.0[word] |= bit;
        new
    }

    pub fn contains(&self, value: ValueId) -> bool {
        self.0
            .get(value.index() / 64)
            .is_some_and(|word| word & (1 << (value.index() % 64)) != 0)
    }

    pub fn len(&self) -> usize {
        self.0.iter().map(|word| word.count_ones() as usize).sum()
    }

    /// Adds every value of `other`.
    pub fn join(&mut self, other: &Values) {
        if self.0.len() < other.0.len() {
            self.0.resize(other.0.len(), 0);
        }
        for (word, more) in self.0.iter_mut().zip(&other.0) {
            *word |= more;
        }
    }

    /// The values in ascending order.
    pub fn iter(&self) -> impl Iterator<Item = ValueId> + '_ {
        self.0.iter().enumerate().flat_map(|(index, &word)| {
            let mut rest = word;
            std::iter::from_fn(move || {
                let bit = (rest != 0).then(|| rest.trailing_zeros())?;
                rest &= rest - 1;
                Some(ValueId(index as u32 * 64 + bit))
            })
        })
    }
}

impl FromIterator<ValueId> for Values {
    fn from_iter<T: IntoIterator<Item = ValueId>>(values: T) -> Self {
        let mut set = Self::default();
        for value in values {
            set.insert(value);
        }
        set
    }
}

/// A search that visits every value once.
#[derive(Default)]
pub(super) struct Walk {
    pub seen: Values,
    pending: Vec<ValueId>,
}

impl Walk {
    pub fn new(start: impl IntoIterator<Item = ValueId>) -> Self {
        let mut walk = Self::default();
        for value in start {
            walk.push(value);
        }
        walk
    }

    pub fn push(&mut self, value: ValueId) {
        if self.seen.insert(value) {
            self.pending.push(value);
        }
    }

    pub fn push_all(&mut self, values: &Values) {
        for (index, &word) in values.0.iter().enumerate() {
            let mut new = word & !self.seen.0.get(index).copied().unwrap_or(0);
            while new != 0 {
                self.push(ValueId(index as u32 * 64 + new.trailing_zeros()));
                new &= new - 1;
            }
        }
    }

    pub fn pop(&mut self) -> Option<ValueId> {
        self.pending.pop()
    }
}
