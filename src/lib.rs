#![doc = include_str!("../README.md")]
#![no_std]

extern crate alloc;

#[cfg(test)]
extern crate std;

use alloc::boxed::Box;
use alloc::{vec, vec::Vec};
use core::fmt::Debug;
use core::num::NonZeroU64;
use core::ops::Range;

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
enum Orientation {
    Clockwise,
    AntiClockwise,
    Colinear,
}

/// A RadixSpline is a read-only learned data structure built over a list of sorted data. This is
/// the learned spline and can be used to estimate a range in a sorted list where an element can
/// appear. It does this by fitting a spline over the data and using a radix table for quick lookups
/// of spline segments that span a points value.
///
/// The key is generic over any unsigned integer but u32 and u64 are expected to be used. Using
/// larger precision integers may result in numeric issues when casting them into f64 for distance
/// calculations. Lower precision is likely not a large enough range of values to benefit from a
/// RadixSpline.
#[cfg_attr(feature = "serde", derive(serde::Deserialize, serde::Serialize))]
pub struct RadixSpline<K> {
    min_key: K,
    max_key: K,
    current_key_count: usize,
    shift_bits: usize,
    max_error: f64,
    radix_table: Box<[u32]>,
    spline_points: Box<[(K, f64)]>,
}

impl<K> RadixSpline<K>
where
    K: Key,
{
    /// Start building the RadixSpline given the minimum and maximum key values for the dataset.
    /// For nonempty input, the first and last keys must match the supplied bounds.
    /// Keys may repeat.
    ///
    /// # Panics
    ///
    /// Panics if `min_key >= max_key`.
    pub fn builder(min_key: K, max_key: K) -> RadixSplineBuilder<K> {
        RadixSplineBuilder::new(min_key, max_key)
    }

    /// Current memory used by the structure. This is useful for benchmarking on storage efficiency.
    pub fn size_in_bytes(&self) -> usize {
        core::mem::size_of::<Self>()
            + self.radix_table.len() * core::mem::size_of::<u32>()
            + self.spline_points.len() * core::mem::size_of::<(K, f64)>()
    }

    fn estimated_position(&self, key: K) -> f64 {
        if key <= self.min_key {
            0.0
        } else if key >= self.max_key {
            (self.current_key_count - 1) as f64
        } else {
            let index = self.get_spline_segment(key);
            let down = self.spline_points[index - 1];
            let up = self.spline_points[index];

            let dx = (up.0 - down.0).to_f64();
            let dy = up.1 - down.1;
            let slope = dy / dx;

            let dk = (key - down.0).to_f64();
            dk * slope + down.1
        }
    }

    fn get_spline_segment(&self, key: K) -> usize {
        let prefix = ((key - self.min_key) >> self.shift_bits)
            .to_usize()
            .expect("radix prefix does not fit in usize");
        assert!(prefix + 1 < self.radix_table.len());

        let begin = self.radix_table[prefix] as usize;
        let end = self.radix_table[prefix + 1] as usize;

        if end - begin < 32 {
            self.spline_points[begin..end]
                .iter()
                .position(|x| x.0 >= key)
                .map(|x| begin + x)
                .unwrap_or(end)
        } else {
            begin + self.spline_points[begin..end].partition_point(|x| x.0 < key)
        }
    }

    /// Returns a search range of at most `2 * max_error + 2` indices.
    /// If the key is present, the range contains at least one occurrence.
    /// An empty spline returns `0..0` for every key.
    pub fn find(&self, key: K) -> Range<usize> {
        if self.current_key_count == 0 {
            return 0..0;
        }

        // Round once. Adding and subtracting the error in floating point can
        // round opposite ends of the same interval in different directions.
        search_range(
            self.estimated_position(key) as usize,
            self.max_error as usize,
            self.current_key_count,
        )
    }
}

fn search_range(position: usize, max_error: usize, key_count: usize) -> Range<usize> {
    let begin = position.saturating_sub(max_error);
    // The end is exclusive and the estimate was rounded down.
    let end = position
        .saturating_add(max_error)
        .saturating_add(2)
        .min(key_count);
    begin..end
}

/// Fluent builder API for the `RadixSpline`.
pub struct RadixSplineBuilder<Key> {
    min_key: Key,
    max_key: Key,
    shift_bits: usize,
    max_error: f64,

    // Each distinct key is fitted at its first occurrence, including the final endpoint.
    previous_point: (Key, f64),
    previous_prefix: usize,

    radix_table: Vec<u32>,
    spline_points: Vec<(Key, f64)>,
    current_key_count: usize,
    distinct_key_count: usize,
    upper_limit: (Key, f64),
    lower_limit: (Key, f64),
}

impl<K> RadixSplineBuilder<K>
where
    K: Key,
{
    /// Equivalent to [`RadixSpline::builder`].
    ///
    /// # Panics
    ///
    /// Panics if `min_key >= max_key`.
    pub fn new(min_key: K, max_key: K) -> Self {
        assert!(min_key < max_key);
        let radix_bits = NonZeroU64::new(18).expect("default radix width is nonzero");
        let shift_bits = num_shift_bits(max_key - min_key, radix_bits);
        let radix_table_capacity = ((max_key - min_key) >> shift_bits)
            .to_usize()
            .expect("radix table size does not fit in usize")
            + 2;
        Self {
            min_key,
            max_key,
            previous_point: (min_key, 0.0),
            previous_prefix: 0,
            shift_bits,
            max_error: 32.0,
            radix_table: vec![0; radix_table_capacity],
            spline_points: vec![],
            current_key_count: 0,
            distinct_key_count: 0,
            upper_limit: (K::zero(), 0.0),
            lower_limit: (K::zero(), 0.0),
        }
    }

    /// Change the max error corridor for the spline. The default is 32.
    ///
    /// # Panics
    ///
    /// This value cannot be changed after data has started to be input into the spline.
    pub fn max_error(&mut self, max_error: K) -> &mut Self {
        if self.current_key_count > 0 {
            panic!("Cannot change radix key after construction has started");
        }
        self.max_error = max_error.to_f64();
        self
    }

    /// Number of bits to use for keys in the radix table. The default is 18.
    /// A zero width would require shifting a full-width key by its entire bit width.
    ///
    /// # Panics
    ///
    /// This value cannot be changed after data has started to be input into the spline.
    pub fn radix_bits(&mut self, radix_bits: NonZeroU64) -> &mut Self {
        if self.current_key_count > 0 {
            panic!("Cannot change radix key after construction has started");
        }
        self.shift_bits = num_shift_bits(self.max_key - self.min_key, radix_bits);
        let radix_table_capacity = ((self.max_key - self.min_key) >> self.shift_bits)
            .to_usize()
            .expect("radix table size does not fit in usize");
        self.radix_table.resize(radix_table_capacity + 2, 0);
        self
    }

    /// Adds a sequence of keys to the spline
    ///
    /// # Panics
    ///
    /// The following constraints must be met for each key or the builder will panic:
    ///
    /// 1. Keys must be in non-decreasing order, including across calls
    /// 2. No element must be less than the minimum key value
    /// 3. No element must be greater than the maximum key value
    pub fn add_keys(&mut self, it: impl Iterator<Item = K>) -> &mut Self {
        for key in it {
            self.add_key(key);
        }
        self
    }

    /// Adds a key to the spline calculation.
    ///
    /// # Panics
    ///
    /// The following constraints must be met or the builder will panic:
    ///
    /// 1. The key must be greater than or equal to the previous key
    /// 2. No element must be less than the minimum key value
    /// 3. No element must be greater than the maximum key value
    pub fn add_key(&mut self, key: K) -> &mut Self {
        assert!(key >= self.min_key);
        assert!(key <= self.max_key);
        assert!(key >= self.previous_point.0);

        self.maybe_add_key_to_spline(key, self.current_key_count as f64);
        self.current_key_count += 1;

        self
    }

    // GreedySplineCorridor implementation
    fn maybe_add_key_to_spline(&mut self, key: K, position: f64) {
        if self.current_key_count == 0 {
            self.distinct_key_count += 1;
            self.add_key_to_spline(key, position);
            self.previous_point = (key, position);
            return;
        }
        if key == self.previous_point.0 {
            // Nothing to do, the key is the same on the curve
            return;
        }
        self.distinct_key_count += 1;

        if self.distinct_key_count == 2 {
            self.upper_limit = (key, position + self.max_error);
            let lower = (position - self.max_error).max(0.0);
            self.lower_limit = (key, lower);
            self.previous_point = (key, position);
            return;
        }

        let (last_point, last_distance) = self.spline_points.last().copied().unwrap();

        let upper_y = position + self.max_error;
        let lower_y = (position - self.max_error).max(0.0);

        assert!(self.upper_limit.0 >= last_point);
        assert!(self.lower_limit.0 >= last_point);
        assert!(key >= last_point);

        let upper_limit_dx = (self.upper_limit.0 - last_point).to_f64();
        let lower_limit_dx = (self.lower_limit.0 - last_point).to_f64();
        let dx = key - last_point;

        assert!(self.upper_limit.1 >= last_distance);
        assert!(position >= last_distance);

        let upper_limit_dy = self.upper_limit.1 - last_distance;
        let lower_limit_dy = self.lower_limit.1 - last_distance;
        let dy = position - last_distance;

        let upper_limit = (upper_limit_dx, upper_limit_dy);
        let lower_limit = (lower_limit_dx, lower_limit_dy);
        let delta = (dx.to_f64(), dy);

        assert_ne!(self.previous_point.0, last_point);

        if compute_orientation(upper_limit, delta) != Orientation::Clockwise
            || compute_orientation(lower_limit, delta) != Orientation::AntiClockwise
        {
            let (prev_key, dist) = self.previous_point;
            self.add_key_to_spline(prev_key, dist);
            self.upper_limit = (key, upper_y);
            self.lower_limit = (key, lower_y);
        } else {
            assert!(upper_y >= last_distance);
            let upper_dy = upper_y - last_distance;
            if compute_orientation(upper_limit, (dx.to_f64(), upper_dy)) == Orientation::Clockwise {
                self.upper_limit = (key, upper_y);
            }

            let lower_dy = lower_y - last_distance;
            if compute_orientation(lower_limit, (dx.to_f64(), lower_dy))
                == Orientation::AntiClockwise
            {
                self.lower_limit = (key, lower_y);
            }
        }
        self.previous_point = (key, position);
    }

    fn add_key_to_spline(&mut self, key: K, position: f64) {
        self.spline_points.push((key, position));
        self.maybe_add_key_to_radix_table(key);
    }

    fn maybe_add_key_to_radix_table(&mut self, key: K) {
        let curr_prefix = ((key - self.min_key) >> self.shift_bits)
            .to_usize()
            .expect("radix prefix does not fit in usize");
        assert!(
            curr_prefix < self.radix_table.len(),
            "radix table contains {} elements but prefix is {}",
            self.radix_table.len(),
            curr_prefix
        );
        if curr_prefix != self.previous_prefix {
            let index = u32::try_from(self.spline_points.len() - 1)
                .expect("radix spline contains more spline points than u32 can index");
            for i in (self.previous_prefix + 1)..=curr_prefix {
                self.radix_table[i] = index;
            }
            self.previous_prefix = curr_prefix;
        }
    }

    fn finalize(&mut self) {
        if let Some(&(last_key, _)) = self.spline_points.last() {
            let (key, position) = self.previous_point;
            assert_eq!(key, self.max_key);
            if key != last_key {
                self.add_key_to_spline(key, position);
            }
        }

        let num_spline_points = u32::try_from(self.spline_points.len())
            .expect("radix spline contains more spline points than u32 can index");
        for i in (self.previous_prefix + 1)..self.radix_table.len() {
            self.radix_table[i] = num_spline_points;
        }
    }

    /// Construct the RadixSpline from the provided data.
    ///
    /// # Panics
    ///
    /// Panics if any keys were added and the last key differs from the declared maximum.
    #[must_use]
    pub fn build(mut self) -> RadixSpline<K> {
        self.finalize();

        RadixSpline {
            min_key: self.min_key,
            max_key: self.max_key,
            current_key_count: self.current_key_count,
            shift_bits: self.shift_bits,
            max_error: self.max_error,
            radix_table: self.radix_table.into_boxed_slice(),
            spline_points: self.spline_points.into_boxed_slice(),
        }
    }
}

fn num_shift_bits<K: Key>(diff: K, radix_bits: NonZeroU64) -> usize {
    let significant_bits = u64::from(K::zero().count_zeros() - diff.leading_zeros());
    usize::try_from(significant_bits.saturating_sub(radix_bits.get()))
        .expect("shift count does not fit in usize")
}

fn compute_orientation(p1: (f64, f64), p2: (f64, f64)) -> Orientation {
    let expr = p1.1 * p2.0 - (p2.1 * p1.0);
    if expr > f64::EPSILON {
        Orientation::Clockwise
    } else if expr < -f64::EPSILON {
        Orientation::AntiClockwise
    } else {
        Orientation::Colinear
    }
}

/// Convenience trait for the spline key.
pub trait Key: num_traits::PrimInt + num_traits::Unsigned + Debug {
    fn to_f64(self) -> f64;
}

impl Key for u32 {
    fn to_f64(self) -> f64 {
        f64::from(self)
    }
}

impl Key for u64 {
    fn to_f64(self) -> f64 {
        self as f64
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hegel::TestCase;
    use hegel::generators::{self as gs, Generator};
    use std::{format, string::ToString};

    /// There is only one valid slice of an empty dataset, regardless of the query.
    #[test]
    fn empty_spline_has_empty_search_ranges() {
        let spline = RadixSpline::builder(1u64, 3).build();
        for key in [0, 1, 2, 3, u64::MAX] {
            assert_eq!(spline.find(key), 0..0);
        }
    }

    #[cfg(kani)]
    #[kani::proof]
    #[kani::unwind(5)]
    fn empty_spline_lookup() {
        let spline = RadixSpline::builder(1u32, 3).build();
        assert_eq!(spline.find(kani::any()), 0..0);
    }

    /// Errors spanning the entire dataset must cover both endpoints and the interior.
    #[test]
    fn maximum_error_covers_all_keys() {
        let mut builder = RadixSpline::builder(0u64, 99);
        builder.max_error(u64::MAX).add_keys(0..100);
        let spline = builder.build();
        for key in [50, 0, 99] {
            assert_eq!(spline.find(key), 0..100);
        }
    }

    /// Independently rounding the two ends can widen the range by one.
    #[test]
    fn range_width_near_integer_estimates() {
        let mut keys = vec![0u64; 54];
        keys.extend(core::iter::repeat_n(49, 33));
        keys.push(1000);
        let mut builder = RadixSpline::builder(0, 1000);
        builder.add_keys(keys.iter().copied());
        let range = builder.build().find(49);
        assert!(keys[range.clone()].contains(&49));
        assert!(range.len() <= 2 * 32 + 2, "{range:?}");
    }

    /// Evenly spaced keys can interpolate to just below a whole index.
    #[test]
    fn range_width_with_distinct_keys() {
        let mut builder = RadixSpline::builder(0u32, 196);
        builder
            .max_error(1)
            .add_keys([0, 49, 98, 147, 196].into_iter());
        let range = builder.build().find(98);
        assert!(range.contains(&2));
        assert!(range.len() <= 4, "{range:?}");
    }

    /// The window must cover the error corridor even at the limits of usize.
    #[cfg(kani)]
    #[kani::proof]
    fn search_range_bounds() {
        let count = kani::any::<usize>();
        let position = kani::any::<usize>();
        let error = kani::any::<usize>();
        kani::assume(position < count);

        let range = search_range(position, error, count);
        assert!(range.contains(&position));
        assert!(range.end <= count);
        assert!(range.len() as u128 <= 2 * error as u128 + 2);

        let index = kani::any::<usize>();
        if index < count && index.abs_diff(position) <= error {
            assert!(range.contains(&index));
        }
    }

    /// Repeating the maximum must leave earlier keys searchable.
    #[test]
    fn repeated_maximum() {
        let keys: Vec<u64> = (0..10).chain(core::iter::repeat_n(10, 100)).collect();
        let mut builder = RadixSpline::builder(0, 10);
        builder.add_keys(keys.iter().copied());
        let spline = builder.build();
        for key in 0..=10 {
            assert!(keys[spline.find(key)].contains(&key), "key {key}");
        }
    }

    #[cfg(kani)]
    #[kani::proof]
    #[kani::unwind(10)]
    fn repeated_maximum_preserves_interior_key() {
        let repeats = kani::any::<u8>();
        kani::assume(repeats <= 8);
        let mut builder = RadixSpline::builder(0u32, 2);
        builder.max_error(1).add_keys(0..=2);
        for _ in 0..repeats {
            builder.add_key(2);
        }
        let spline = builder.build();
        assert!(spline.find(1).contains(&1));
    }

    #[test]
    fn basic_behavioural() {
        let mut builder = RadixSpline::builder(0u64, 1000u64);
        builder.add_keys(0..=1000);
        let spline = builder.build();

        let range = spline.find(50);

        assert!(range.contains(&50));
    }

    /// A spline uses the key's native width without changing lookup behaviour.
    #[test]
    fn supports_u32_keys() {
        let mut builder = RadixSpline::builder(0u32, 1000u32);
        builder.add_keys(0..=1000);
        let spline = builder.build();

        assert!(spline.find(50).contains(&50));
    }

    // Compare a search within the window to the whole sorted slice. Any
    // occurrence is valid, even when a run is longer than the entire window.
    fn check_lookups<K: Key>(spline: &RadixSpline<K>, data: &[K], error: u64, probe: K) {
        let distinct = data.chunk_by(|a, b| a == b).map(|run| run[0]);
        for key in distinct.chain([probe, K::zero(), K::max_value()]) {
            let range = spline.find(key);
            assert!(
                range.len() as u128 <= 2 * u128::from(error) + 2,
                "{key:?}: {range:?}"
            );
            assert_eq!(
                data[range.clone()].binary_search(&key).is_ok(),
                data.binary_search(&key).is_ok(),
                "{key:?}: {range:?}",
            );
        }
    }

    #[hegel::test]
    fn construct_spline(tc: TestCase) {
        let mut data = tc.draw(
            gs::vecs(gs::integers::<u64>())
                .min_size(2)
                .max_size(20)
                .filter(|v| {
                    let first = &v[0];
                    v[1..].iter().any(|x| x != first)
                }),
        );
        data.sort();

        let min = data[0];
        let max = data[data.len() - 1];

        let mut builder = RadixSpline::builder(min, max);
        let error = tc.draw(gs::integers().min_value(5).max_value(30));
        let bits = tc.draw(gs::integers().max_value(25).min_value(8));
        builder
            .max_error(error)
            .radix_bits(NonZeroU64::new(bits).expect("generated width is at least 8"));
        builder.add_keys(data.iter().copied());
        check_lookups(&builder.build(), &data, error, tc.draw(gs::integers()));
    }

    #[hegel::test]
    fn can_find_elements(tc: TestCase) {
        let mut data = tc.draw(gs::vecs(gs::integers::<u64>()).min_size(2).filter(|v| {
            let first = &v[0];
            v[1..].iter().any(|x| x != first)
        }));
        data.sort();

        let min = data[0];
        let max = data[data.len() - 1];

        let mut builder = RadixSpline::builder(min, max);
        builder.add_keys(data.iter().copied());
        check_lookups(&builder.build(), &data, 32, tc.draw(gs::integers()));
    }

    /// Draw run lengths independently of key spacing so large jumps in rank
    /// are common even for sparse, full-width keys.
    fn check_duplicate_runs<K>(tc: TestCase)
    where
        K: Key + gs::Integer + Into<u64> + From<u8> + Send + Sync,
    {
        let mut runs = tc.draw(
            gs::vecs(gs::tuples2(
                gs::integers::<K>(),
                gs::integers::<usize>().min_value(1).max_value(128),
            ))
            .min_size(2),
        );
        runs.sort_unstable_by_key(|&(key, _)| key);
        let min = runs[0].0;
        let max = runs[runs.len() - 1].0;
        tc.assume(min != max);
        let data: Vec<_> = runs
            .into_iter()
            .flat_map(|(key, len)| core::iter::repeat_n(key, len))
            .collect();

        let error = tc.draw(hegel::one_of!(
            gs::integers::<K>(),
            gs::integers::<K>().max_value(64u8.into()),
            gs::sampled_from(&[K::zero(), K::one(), K::MAX]),
        ));
        let bits = tc.draw(gs::integers().min_value(1).max_value(12));
        let split = tc.draw(gs::integers().max_value(data.len()));
        let mut builder = RadixSplineBuilder::new(min, max);
        builder
            .radix_bits(NonZeroU64::new(bits).expect("generated width is at least 1"))
            .max_error(error)
            .add_keys(data[..split].iter().copied());
        for &key in &data[split..] {
            builder.add_key(key);
        }
        check_lookups(
            &builder.build(),
            &data,
            error.into(),
            tc.draw(gs::integers()),
        );
    }

    #[hegel::test]
    fn duplicate_runs_u32(tc: TestCase) {
        check_duplicate_runs::<u32>(tc);
    }

    #[hegel::test]
    fn duplicate_runs_u64(tc: TestCase) {
        check_duplicate_runs::<u64>(tc);
    }

    /// A constant stride puts the exact interpolation on integer boundaries,
    /// where a rounding error can change the width of an unclipped window.
    #[hegel::test]
    fn evenly_spaced_keys(tc: TestCase) {
        let last = tc.draw(gs::integers::<u64>().min_value(4).max_value(256));
        let stride = tc.draw(
            gs::integers::<u64>()
                .min_value(1)
                .max_value(u64::MAX / last),
        );
        let data: Vec<_> = (0..=last).map(|i| i * stride).collect();
        let error = tc.draw(gs::integers().max_value(last / 2 - 1));
        let mut builder = RadixSpline::builder(0, last * stride);
        builder
            .radix_bits(NonZeroU64::MIN)
            .max_error(error)
            .add_keys(data.iter().copied());
        check_lookups(&builder.build(), &data, error, tc.draw(gs::integers()));
    }

    #[hegel::test]
    #[should_panic]
    fn data_must_be_sorted(tc: TestCase) {
        let data = tc.draw(
            gs::vecs(gs::integers::<u64>())
                .min_size(2)
                .filter(|v| {
                    let first = &v[0];
                    v[1..].iter().any(|x| x != first)
                })
                .filter(|v| {
                    let mut x = v.clone();
                    x.sort();

                    v != &x
                }),
        );

        let min = data.iter().copied().min().unwrap();
        let max = data.iter().copied().max().unwrap();

        let mut builder = RadixSpline::builder(min, max);
        builder.add_keys(data.iter().copied());
    }

    #[cfg(kani)]
    #[kani::proof]
    #[kani::unwind(16)]
    fn spline_searching_checks() {
        let data = vec![
            1, 2, 3, 55, 56, 57, 110, 111, 112, 165, 166, 167, 277, 278, 279,
        ];
        let mut builder = RadixSpline::builder(1u64, 279u64);
        builder.max_error(3);
        builder.radix_bits(NonZeroU64::new(4).expect("four bits is nonzero"));
        builder.add_keys(data.iter().copied());
        let spline = builder.build();

        let max_width = 2 * spline.max_error as usize + 2;

        let selected = kani::any::<u8>() as usize;
        kani::assume(selected < data.len());

        let search_for = data[selected];
        let range = spline.find(search_for);
        assert!(range.len() <= max_width);

        let mut found = false;
        for index in range {
            if data[index] == search_for {
                found = true;
            }
        }
        assert!(found);

        let arbitrary_key = u64::from(kani::any::<u16>());
        kani::assume(arbitrary_key <= 280);

        let range = spline.find(arbitrary_key);

        assert!(range.len() <= max_width);
        assert!(range.start <= range.end);
        assert!(range.end <= data.len());
    }

    #[cfg(kani)]
    #[kani::proof]
    fn shift_bits_valid() {
        let radix_bits: NonZeroU64 = kani::any();
        assert!(num_shift_bits(kani::any::<u32>(), radix_bits) < u32::BITS as usize);
        assert!(num_shift_bits(kani::any::<u64>(), radix_bits) < u64::BITS as usize);
    }

    #[cfg(kani)]
    #[kani::proof]
    fn compute_orientation_numerically_safe() {
        let x1: u64 = kani::any();
        let y1: f64 = kani::any();
        let x2: u64 = kani::any();
        let y2: f64 = kani::any();

        kani::assume(y1 >= 0.0 && y1 < u64::MAX as f64);
        kani::assume(y2 >= 0.0 && y2 < u64::MAX as f64);

        compute_orientation((x1 as f64, y1), (x2 as f64, y2));
    }
}
