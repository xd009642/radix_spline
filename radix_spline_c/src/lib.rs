use radix_spline::RadixSpline;
use std::num::NonZeroU64;

#[repr(C)]
pub struct RadixSplineSearchBound {
    pub start: usize,
    pub stop: usize,
}

pub struct RadixSplineU64(RadixSpline<u64>);

/// Finds the search bound for `key`.
///
/// # Safety
///
/// `spline` must be a live pointer returned by [`radix_spline_u64_build`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn radix_spline_u64_find(
    spline: *const RadixSplineU64,
    key: u64,
) -> RadixSplineSearchBound {
    // SAFETY: The C API requires a live pointer returned by its build function.
    let spline = unsafe {
        spline
            .as_ref()
            .expect("radix spline pointer must not be null")
    };

    let range = spline.0.find(key);
    RadixSplineSearchBound {
        start: range.start,
        stop: range.end,
    }
}

/// Builds an index over a sorted array of keys. Returns null for a null pointer,
/// fewer than two distinct keys, or zero radix bits.
///
/// # Safety
///
/// `keys` must point to `key_count` readable values for the duration of this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn radix_spline_u64_build(
    keys: *const u64,
    key_count: usize,
    radix_bits: u64,
    max_error: u64,
) -> *mut RadixSplineU64 {
    let Some(radix_bits) = NonZeroU64::new(radix_bits) else {
        return std::ptr::null_mut();
    };
    if keys.is_null() || key_count < 2 {
        return std::ptr::null_mut();
    }

    // SAFETY: The caller promises `keys` references `key_count` readable values.
    let keys = unsafe { std::slice::from_raw_parts(keys, key_count) };

    if keys[0] == keys[key_count - 1] {
        return std::ptr::null_mut();
    }

    let mut builder = RadixSpline::builder(keys[0], keys[key_count - 1]);
    builder.radix_bits(radix_bits).max_error(max_error);
    builder.add_keys(keys.iter().copied());

    Box::into_raw(Box::new(RadixSplineU64(builder.build())))
}

/// Returns the allocated size of an index in bytes.
///
/// # Safety
///
/// `spline` must be a live pointer returned by [`radix_spline_u64_build`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn radix_spline_u64_size(spline: *const RadixSplineU64) -> usize {
    // SAFETY: The C API requires a live pointer returned by its build function.
    unsafe {
        spline
            .as_ref()
            .expect("radix spline pointer must not be null")
    }
    .0
    .size_in_bytes()
}

/// Destroys an index, accepting null as a no-op.
///
/// # Safety
///
/// A non-null `spline` must have been returned by [`radix_spline_u64_build`] and
/// must not be used or destroyed again after this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn radix_spline_u64_destroy(spline: *mut RadixSplineU64) {
    if !spline.is_null() {
        // SAFETY: The pointer came from build and ownership is transferred once.
        drop(unsafe { Box::from_raw(spline) });
    }
}

pub struct RadixSplineU32(RadixSpline<u32>);

/// Finds the search bound for `key`.
///
/// # Safety
///
/// `spline` must be a live pointer returned by [`radix_spline_u32_build`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn radix_spline_u32_find(
    spline: *const RadixSplineU32,
    key: u32,
) -> RadixSplineSearchBound {
    // SAFETY: The C API requires a live pointer returned by its build function.
    let spline = unsafe {
        spline
            .as_ref()
            .expect("radix spline pointer must not be null")
    };

    let range = spline.0.find(key);
    RadixSplineSearchBound {
        start: range.start,
        stop: range.end,
    }
}

/// Builds an index over a sorted array of keys. Returns null for a null pointer,
/// fewer than two distinct keys, or zero radix bits.
///
/// # Safety
///
/// `keys` must point to `key_count` readable values for the duration of this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn radix_spline_u32_build(
    keys: *const u32,
    key_count: usize,
    radix_bits: u64,
    max_error: u32,
) -> *mut RadixSplineU32 {
    let Some(radix_bits) = NonZeroU64::new(radix_bits) else {
        return std::ptr::null_mut();
    };
    if keys.is_null() || key_count < 2 {
        return std::ptr::null_mut();
    }

    // SAFETY: The caller promises `keys` references `key_count` readable values.
    let keys = unsafe { std::slice::from_raw_parts(keys, key_count) };

    if keys[0] == keys[key_count - 1] {
        return std::ptr::null_mut();
    }

    let mut builder = RadixSpline::builder(keys[0], keys[key_count - 1]);
    builder.radix_bits(radix_bits).max_error(max_error);
    builder.add_keys(keys.iter().copied());

    Box::into_raw(Box::new(RadixSplineU32(builder.build())))
}

/// Returns the allocated size of an index in bytes.
///
/// # Safety
///
/// `spline` must be a live pointer returned by [`radix_spline_u32_build`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn radix_spline_u32_size(spline: *const RadixSplineU32) -> usize {
    // SAFETY: The C API requires a live pointer returned by its build function.
    unsafe {
        spline
            .as_ref()
            .expect("radix spline pointer must not be null")
    }
    .0
    .size_in_bytes()
}

/// Destroys an index, accepting null as a no-op.
///
/// # Safety
///
/// A non-null `spline` must have been returned by [`radix_spline_u32_build`] and
/// must not be used or destroyed again after this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn radix_spline_u32_destroy(spline: *mut RadixSplineU32) {
    if !spline.is_null() {
        // SAFETY: The pointer came from build and ownership is transferred once.
        drop(unsafe { Box::from_raw(spline) });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Zero radix bits would shift a full-width key by its entire bit width.
    #[test]
    fn build_rejects_zero_radix_bits() {
        let keys32 = [0, u32::MAX];
        let keys64 = [0, u64::MAX];
        // SAFETY: Both arrays remain readable for the duration of the calls.
        unsafe {
            assert!(radix_spline_u32_build(keys32.as_ptr(), keys32.len(), 0, 32).is_null());
            assert!(radix_spline_u64_build(keys64.as_ptr(), keys64.len(), 0, 32).is_null());
        }
    }

    /// Sorted arrays need two distinct keys. Repetition alone is valid.
    #[test]
    fn build_requires_distinct_endpoints() {
        let keys32 = [7u32, 7, 8];
        let keys64 = [7u64, 7, 8];

        // SAFETY: Both arrays outlive the calls and each live index is destroyed once.
        unsafe {
            assert!(radix_spline_u32_build(keys32.as_ptr(), 2, 18, 32).is_null());
            assert!(radix_spline_u64_build(keys64.as_ptr(), 2, 18, 32).is_null());

            let small = radix_spline_u32_build(keys32.as_ptr(), keys32.len(), 18, 32);
            let large = radix_spline_u64_build(keys64.as_ptr(), keys64.len(), 18, 32);
            assert!(!small.is_null());
            assert!(!large.is_null());
            let a = radix_spline_u32_find(small, 8);
            let b = radix_spline_u64_find(large, 8);
            radix_spline_u32_destroy(small);
            radix_spline_u64_destroy(large);
            assert!((a.start..a.stop).contains(&2));
            assert!((b.start..b.stop).contains(&2));
        }
    }
}
