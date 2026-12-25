// Copyright (c) the JPEG XL Project Authors. All rights reserved.
//
// Use of this source code is governed by a BSD-style
// license that can be found in the LICENSE file.

//! Fixed-size operations on the four independent modular predictors.
//! Use the architecture baseline so row loops need no per-pixel dispatch.

/// Combine the three neighboring error histories for the next prediction.
#[inline(always)]
pub fn neighbor_errors(n: [u32; 4], nw: [u32; 4], ne: [u32; 4]) -> [u32; 4] {
    #[cfg(all(target_arch = "x86_64", feature = "sse42"))]
    {
        use std::arch::x86_64::*;
        // SAFETY: SSE2 is a baseline feature. Every load and store covers
        // exactly four u32s with no additional alignment requirement.
        unsafe {
            let load = |a: &[u32; 4]| _mm_loadu_si128(a.as_ptr().cast());
            let sum = _mm_add_epi32(load(&n), _mm_add_epi32(load(&nw), load(&ne)));
            let mut out = [0; 4];
            _mm_storeu_si128(out.as_mut_ptr().cast(), sum);
            out
        }
    }
    #[cfg(all(target_arch = "aarch64", target_feature = "neon", feature = "neon"))]
    {
        use std::arch::aarch64::*;
        // SAFETY: NEON is enabled and each array contains four lanes.
        unsafe {
            let sum = vaddq_u32(
                vld1q_u32(n.as_ptr()),
                vaddq_u32(vld1q_u32(nw.as_ptr()), vld1q_u32(ne.as_ptr())),
            );
            let mut out = [0; 4];
            vst1q_u32(out.as_mut_ptr(), sum);
            out
        }
    }
    #[cfg(not(any(
        all(target_arch = "x86_64", feature = "sse42"),
        all(target_arch = "aarch64", target_feature = "neon", feature = "neon")
    )))]
    std::array::from_fn(|i| n[i].wrapping_add(nw[i]).wrapping_add(ne[i]))
}

/// Compute the rounded absolute errors in the JPEG XL three-bit fixed point format.
#[inline(always)]
pub fn errors(predictions: [i64; 4], value: i64) -> [u32; 4] {
    #[cfg(all(target_arch = "x86_64", feature = "sse42"))]
    {
        use std::arch::x86_64::*;
        // SAFETY: SSE2 is a baseline x86-64 feature. Each load accesses
        // exactly two elements of the array, and storeu writes four u32s.
        unsafe {
            let v = _mm_set1_epi64x(value);
            let pair = |p| {
                let diff = _mm_sub_epi64(_mm_loadu_si128(p), v);
                let sign = _mm_srai_epi32::<31>(_mm_shuffle_epi32::<0xf5>(diff));
                let abs = _mm_sub_epi64(_mm_xor_si128(diff, sign), sign);
                _mm_srli_epi64::<3>(_mm_add_epi64(abs, _mm_set1_epi64x(3)))
            };
            let lo = pair(predictions.as_ptr().cast());
            let hi = pair(predictions.as_ptr().add(2).cast());
            let even = _mm_shuffle_ps::<0x88>(_mm_castsi128_ps(lo), _mm_castsi128_ps(hi));
            let mut out = [0; 4];
            _mm_storeu_si128(out.as_mut_ptr().cast(), _mm_castps_si128(even));
            out
        }
    }
    #[cfg(all(target_arch = "aarch64", target_feature = "neon", feature = "neon"))]
    {
        use std::arch::aarch64::*;
        // SAFETY: NEON is enabled at compile time. The two unaligned
        // loads cover the four input values, and the store covers out.
        unsafe {
            let v = vdupq_n_s64(value);
            let pair = |p| {
                let abs = vabsq_s64(vsubq_s64(vld1q_s64(p), v));
                vshrn_n_s64::<3>(vaddq_s64(abs, vdupq_n_s64(3)))
            };
            let ptr = predictions.as_ptr();
            let mut out = [0; 4];
            vst1q_u32(
                out.as_mut_ptr(),
                vreinterpretq_u32_s32(vcombine_s32(pair(ptr), pair(ptr.add(2)))),
            );
            out
        }
    }
    #[cfg(not(any(
        all(target_arch = "x86_64", feature = "sse42"),
        all(target_arch = "aarch64", target_feature = "neon", feature = "neon")
    )))]
    predictions.map(|p| (p.wrapping_sub(value).unsigned_abs().wrapping_add(3) >> 3) as u32)
}

#[cfg(test)]
mod tests {
    #[test]
    fn independent_wrapping_lanes() {
        assert_eq!(
            super::neighbor_errors([0, 1, 2, u32::MAX], [1, 2, 3, 4], [5, 6, 7, 8]),
            [6, 9, 12, 11]
        );
    }

    #[test]
    fn signed_and_wide_errors() {
        for v in [-123456789, 0, 5, 1 << 35] {
            for p in [[0, 1, -3, 5], [-8, 8, 9, -9], [1 << 40, -(1 << 39), 7, -4]] {
                assert_eq!(
                    super::errors(p, v),
                    p.map(|x| ((x.abs_diff(v) + 3) >> 3) as u32)
                );
            }
        }
    }
}
