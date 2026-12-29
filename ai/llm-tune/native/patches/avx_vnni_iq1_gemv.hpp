/*
 * avx_vnni_iq1_gemv.hpp — Reference Planar 2-Bit LUT GEMV Microkernel (AVX-VNNI / AVX-512 VNNI / AVX2 / NEON)
 *
 * Optimised for OSmund low-bit CPU inference:
 *   - 4 independent vector accumulators (`acc0..acc3`) hide `vpdpbusd` 5-cycle latency on Raptor Lake / Zen 4-5.
 *   - Reuses `w_lo_nib` (`v_lut_lo` duplicates `lut4[i & 3]` across 0..15), removing 2 vector ANDs per 128-weight tile.
 *   - `dot_2bit_lut_u8_4row` computes 4 output rows simultaneously while loading activations once (4x lower activation BW).
 *   - Native ARM64 NEON (`vqtbl1q_s8` + `vdotq_s32` / `vmull`) support for Apple Silicon & ARM64 headless nodes.
 *
 * Layout contract:
 *   - `n_bytes` MUST be a multiple of 32 (128 weights per planar 32-byte tile).
 *   - Within each 32-byte weight tile `w[0..31]`:
 *       bits [1:0] pair with act[0..31]
 *       bits [3:2] pair with act[32..63]
 *       bits [5:4] pair with act[64..95]
 *       bits [7:6] pair with act[96..127]
 *   - `lut4[0..3]` entries must satisfy |lut4[k]| <= 63 so non-VNNI AVX2 `maddubs` never saturates.
 */
#pragma once

#include <cassert>
#include <cstddef>
#include <cstdint>

#if defined(__x86_64__) || defined(_M_X64)
#include <immintrin.h>
#elif defined(__aarch64__) || defined(_M_ARM64)
#include <arm_neon.h>
#endif

namespace obuntu_llm {

#if defined(__AVX2__)
static inline int32_t _hsum256_epi32(__m256i v) {
    __m128i lo = _mm256_castsi256_si128(v);
    __m128i hi = _mm256_extracti128_si256(v, 1);
    __m128i s = _mm_add_epi32(lo, hi);
    s = _mm_add_epi32(s, _mm_shuffle_epi32(s, _MM_SHUFFLE(2, 3, 0, 1)));
    s = _mm_add_epi32(s, _mm_shuffle_epi32(s, _MM_SHUFFLE(1, 0, 3, 2)));
    return _mm_cvtsi128_si32(s);
}
#endif

inline int32_t dot_2bit_lut_u8_block(
    const uint8_t *packed_w2,
    const uint8_t *act_u8,
    size_t n_bytes,
    const int8_t lut4[4]
) {
    assert((n_bytes % 32) == 0 && "dot_2bit_lut_u8_block requires n_bytes to be a multiple of 32");
#if defined(__AVX2__)
    alignas(32) int8_t lut_lo[32];
    alignas(32) int8_t lut_hi[32];
    for (int i = 0; i < 16; ++i) {
        lut_lo[i] = lut_lo[i + 16] = lut4[i & 3];
        lut_hi[i] = lut_hi[i + 16] = lut4[(i >> 2) & 3];
    }
    const __m256i v_lut_lo = _mm256_load_si256(reinterpret_cast<const __m256i *>(lut_lo));
    const __m256i v_lut_hi = _mm256_load_si256(reinterpret_cast<const __m256i *>(lut_hi));
    const __m256i mask_nib = _mm256_set1_epi8(0x0F);
    __m256i acc0 = _mm256_setzero_si256();
    __m256i acc1 = _mm256_setzero_si256();
    __m256i acc2 = _mm256_setzero_si256();
    __m256i acc3 = _mm256_setzero_si256();
#if !(defined(__AVXVNNI__) || (defined(__AVX512VNNI__) && defined(__AVX512VL__)))
    const __m256i ones = _mm256_set1_epi16(1);
#endif

    for (size_t i = 0; i < n_bytes; i += 32) {
        _mm_prefetch(reinterpret_cast<const char *>(packed_w2 + i + 128), _MM_HINT_T0);
        _mm_prefetch(reinterpret_cast<const char *>(act_u8 + (i + 128) * 4), _MM_HINT_T0);

        __m256i w = _mm256_loadu_si256(reinterpret_cast<const __m256i *>(packed_w2 + i));
        __m256i w_lo_nib = _mm256_and_si256(w, mask_nib);
        __m256i w_hi_nib = _mm256_and_si256(_mm256_srli_epi16(w, 4), mask_nib);

        // v_lut_lo maps nibble [3:0] -> lut4[bits 1:0], v_lut_hi maps nibble [3:0] -> lut4[bits 3:2]
        __m256i w0 = _mm256_shuffle_epi8(v_lut_lo, w_lo_nib);
        __m256i w1 = _mm256_shuffle_epi8(v_lut_hi, w_lo_nib);
        __m256i w2 = _mm256_shuffle_epi8(v_lut_lo, w_hi_nib);
        __m256i w3 = _mm256_shuffle_epi8(v_lut_hi, w_hi_nib);

        const uint8_t *a_ptr = act_u8 + i * 4;
        __m256i a0 = _mm256_loadu_si256(reinterpret_cast<const __m256i *>(a_ptr + 0));
        __m256i a1 = _mm256_loadu_si256(reinterpret_cast<const __m256i *>(a_ptr + 32));
        __m256i a2 = _mm256_loadu_si256(reinterpret_cast<const __m256i *>(a_ptr + 64));
        __m256i a3 = _mm256_loadu_si256(reinterpret_cast<const __m256i *>(a_ptr + 96));

#if defined(__AVXVNNI__) || (defined(__AVX512VNNI__) && defined(__AVX512VL__))
        acc0 = _mm256_dpbusd_epi32(acc0, a0, w0);
        acc1 = _mm256_dpbusd_epi32(acc1, a1, w1);
        acc2 = _mm256_dpbusd_epi32(acc2, a2, w2);
        acc3 = _mm256_dpbusd_epi32(acc3, a3, w3);
#else
        acc0 = _mm256_add_epi32(acc0, _mm256_madd_epi16(_mm256_maddubs_epi16(a0, w0), ones));
        acc1 = _mm256_add_epi32(acc1, _mm256_madd_epi16(_mm256_maddubs_epi16(a1, w1), ones));
        acc2 = _mm256_add_epi32(acc2, _mm256_madd_epi16(_mm256_maddubs_epi16(a2, w2), ones));
        acc3 = _mm256_add_epi32(acc3, _mm256_madd_epi16(_mm256_maddubs_epi16(a3, w3), ones));
#endif
    }

    __m256i acc = _mm256_add_epi32(_mm256_add_epi32(acc0, acc1), _mm256_add_epi32(acc2, acc3));
    return _hsum256_epi32(acc);
#elif defined(__aarch64__) || defined(_M_ARM64)
    int8_t lut_lo_arr[16], lut_hi_arr[16];
    for (int i = 0; i < 16; ++i) {
        lut_lo_arr[i] = lut4[i & 3];
        lut_hi_arr[i] = lut4[(i >> 2) & 3];
    }
    const int8x16_t v_lut_lo = vld1q_s8(lut_lo_arr);
    const int8x16_t v_lut_hi = vld1q_s8(lut_hi_arr);
    const uint8x16_t mask_nib = vdupq_n_u8(0x0F);
    int32x4_t acc = vdupq_n_s32(0);

    for (size_t i = 0; i < n_bytes; i += 32) {
        const uint8_t *a_ptr = act_u8 + i * 4;
        for (size_t half = 0; half < 2; ++half) {
            uint8x16_t w = vld1q_u8(packed_w2 + i + half * 16);
            uint8x16_t lo_nib = vandq_u8(w, mask_nib);
            uint8x16_t hi_nib = vshrq_n_u8(w, 4);
            int8x16_t ws[4] = {
                vqtbl1q_s8(v_lut_lo, lo_nib),
                vqtbl1q_s8(v_lut_hi, lo_nib),
                vqtbl1q_s8(v_lut_lo, hi_nib),
                vqtbl1q_s8(v_lut_hi, hi_nib),
            };
            for (int q = 0; q < 4; ++q) {
                uint8x16_t a = vld1q_u8(a_ptr + q * 32 + half * 16);
                int16x8_t a_lo = vreinterpretq_s16_u16(vmovl_u8(vget_low_u8(a)));
                int16x8_t a_hi = vreinterpretq_s16_u16(vmovl_u8(vget_high_u8(a)));
                int16x8_t w_lo = vmovl_s8(vget_low_s8(ws[q]));
                int16x8_t w_hi = vmovl_s8(vget_high_s8(ws[q]));
                acc = vmlal_s16(acc, vget_low_s16(a_lo), vget_low_s16(w_lo));
                acc = vmlal_s16(acc, vget_high_s16(a_lo), vget_high_s16(w_lo));
                acc = vmlal_s16(acc, vget_low_s16(a_hi), vget_low_s16(w_hi));
                acc = vmlal_s16(acc, vget_high_s16(a_hi), vget_high_s16(w_hi));
            }
        }
    }
    return vaddvq_s32(acc);
#else
    int32_t sum = 0;
    for (size_t i = 0; i < n_bytes; i += 32) {
        const uint8_t *a_ptr = act_u8 + i * 4;
        for (size_t j = 0; j < 32; ++j) {
            uint8_t b = packed_w2[i + j];
            sum += static_cast<int32_t>(a_ptr[0 + j]) * static_cast<int32_t>(lut4[(b >> 0) & 3]);
            sum += static_cast<int32_t>(a_ptr[32 + j]) * static_cast<int32_t>(lut4[(b >> 2) & 3]);
            sum += static_cast<int32_t>(a_ptr[64 + j]) * static_cast<int32_t>(lut4[(b >> 4) & 3]);
            sum += static_cast<int32_t>(a_ptr[96 + j]) * static_cast<int32_t>(lut4[(b >> 6) & 3]);
        }
    }
    return sum;
#endif
}

/*
 * 4-row register-blocked GEMV: computes 4 dot products against the SAME activation vector `act_u8`
 * in a single pass, cutting activation memory reads by 4x during memory-bound token decode.
 */
inline void dot_2bit_lut_u8_4row(
    const uint8_t *row0,
    const uint8_t *row1,
    const uint8_t *row2,
    const uint8_t *row3,
    const uint8_t *act_u8,
    size_t n_bytes,
    const int8_t lut4[4],
    int32_t out4[4]
) {
    assert((n_bytes % 32) == 0 && "dot_2bit_lut_u8_4row requires n_bytes to be a multiple of 32");
#if defined(__AVX2__)
    alignas(32) int8_t lut_lo[32];
    alignas(32) int8_t lut_hi[32];
    for (int i = 0; i < 16; ++i) {
        lut_lo[i] = lut_lo[i + 16] = lut4[i & 3];
        lut_hi[i] = lut_hi[i + 16] = lut4[(i >> 2) & 3];
    }
    const __m256i v_lut_lo = _mm256_load_si256(reinterpret_cast<const __m256i *>(lut_lo));
    const __m256i v_lut_hi = _mm256_load_si256(reinterpret_cast<const __m256i *>(lut_hi));
    const __m256i mask_nib = _mm256_set1_epi8(0x0F);
    const uint8_t *rows[4] = {row0, row1, row2, row3};
    __m256i acc[4] = {
        _mm256_setzero_si256(), _mm256_setzero_si256(),
        _mm256_setzero_si256(), _mm256_setzero_si256(),
    };
#if !(defined(__AVXVNNI__) || (defined(__AVX512VNNI__) && defined(__AVX512VL__)))
    const __m256i ones = _mm256_set1_epi16(1);
#endif

    for (size_t i = 0; i < n_bytes; i += 32) {
        const uint8_t *a_ptr = act_u8 + i * 4;
        __m256i a0 = _mm256_loadu_si256(reinterpret_cast<const __m256i *>(a_ptr + 0));
        __m256i a1 = _mm256_loadu_si256(reinterpret_cast<const __m256i *>(a_ptr + 32));
        __m256i a2 = _mm256_loadu_si256(reinterpret_cast<const __m256i *>(a_ptr + 64));
        __m256i a3 = _mm256_loadu_si256(reinterpret_cast<const __m256i *>(a_ptr + 96));

        for (int r = 0; r < 4; ++r) {
            __m256i w = _mm256_loadu_si256(reinterpret_cast<const __m256i *>(rows[r] + i));
            __m256i w_lo = _mm256_and_si256(w, mask_nib);
            __m256i w_hi = _mm256_and_si256(_mm256_srli_epi16(w, 4), mask_nib);
            __m256i w0 = _mm256_shuffle_epi8(v_lut_lo, w_lo);
            __m256i w1 = _mm256_shuffle_epi8(v_lut_hi, w_lo);
            __m256i w2 = _mm256_shuffle_epi8(v_lut_lo, w_hi);
            __m256i w3 = _mm256_shuffle_epi8(v_lut_hi, w_hi);
#if defined(__AVXVNNI__) || (defined(__AVX512VNNI__) && defined(__AVX512VL__))
            acc[r] = _mm256_dpbusd_epi32(acc[r], a0, w0);
            acc[r] = _mm256_dpbusd_epi32(acc[r], a1, w1);
            acc[r] = _mm256_dpbusd_epi32(acc[r], a2, w2);
            acc[r] = _mm256_dpbusd_epi32(acc[r], a3, w3);
#else
            acc[r] = _mm256_add_epi32(acc[r], _mm256_madd_epi16(_mm256_maddubs_epi16(a0, w0), ones));
            acc[r] = _mm256_add_epi32(acc[r], _mm256_madd_epi16(_mm256_maddubs_epi16(a1, w1), ones));
            acc[r] = _mm256_add_epi32(acc[r], _mm256_madd_epi16(_mm256_maddubs_epi16(a2, w2), ones));
            acc[r] = _mm256_add_epi32(acc[r], _mm256_madd_epi16(_mm256_maddubs_epi16(a3, w3), ones));
#endif
        }
    }
    for (int r = 0; r < 4; ++r) {
        out4[r] = _hsum256_epi32(acc[r]);
    }
#else
    out4[0] = dot_2bit_lut_u8_block(row0, act_u8, n_bytes, lut4);
    out4[1] = dot_2bit_lut_u8_block(row1, act_u8, n_bytes, lut4);
    out4[2] = dot_2bit_lut_u8_block(row2, act_u8, n_bytes, lut4);
    out4[3] = dot_2bit_lut_u8_block(row3, act_u8, n_bytes, lut4);
#endif
}

} /* namespace obuntu_llm */
