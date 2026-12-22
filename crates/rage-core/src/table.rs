use core::marker::PhantomData;
use core::ops::{Index, IndexMut};

/// A type that can index a [`Table`]. `index` must be below the table's length.
pub trait Key: Copy {
    fn index(self) -> usize;
}

/// A fixed table indexed by a typed key.
///
/// The length is a power of two and the index is masked, so a lookup can neither panic nor read
/// the wrong table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Table<K, T, const N: usize> {
    items: [T; N],
    key: PhantomData<K>,
}

impl<K, T, const N: usize> Table<K, T, N> {
    #[must_use]
    pub const fn new(items: [T; N]) -> Self {
        const {
            assert!(
                N.is_power_of_two(),
                "a table's length must be a power of two"
            );
        }
        Self {
            items,
            key: PhantomData,
        }
    }

    /// The entries in index order.
    #[must_use]
    pub const fn as_array(&self) -> &[T; N] {
        &self.items
    }
}

impl<T, const N: usize> Table<usize, T, N> {
    /// Some neighbouring entries. Nothing if the range does not fit the table.
    #[inline]
    pub fn range_mut(&mut self, range: core::ops::Range<usize>) -> &mut [T] {
        self.items.get_mut(range).unwrap_or_default()
    }

    /// An entry to change, together with the one before it. There is none before the first.
    #[inline]
    #[must_use]
    pub fn after_previous(&mut self, index: usize) -> Option<(&T, &mut T)> {
        let (before, rest) = self.items.split_at_mut_checked(index & (N - 1))?;
        Some((before.last()?, rest.first_mut()?))
    }
}

impl<K: Key, T, const N: usize> Index<K> for Table<K, T, N> {
    type Output = T;

    #[inline]
    #[expect(clippy::indexing_slicing, reason = "the mask keeps the index in range")]
    fn index(&self, index: K) -> &T {
        &self.items[index.index() & (N - 1)]
    }
}

impl<K: Key, T, const N: usize> IndexMut<K> for Table<K, T, N> {
    #[inline]
    #[expect(clippy::indexing_slicing, reason = "the mask keeps the index in range")]
    fn index_mut(&mut self, index: K) -> &mut T {
        &mut self.items[index.index() & (N - 1)]
    }
}

/// Plain numbers are masked like every other key.
impl Key for usize {
    #[inline]
    fn index(self) -> usize {
        self
    }
}
