/*
 * engram_hot_cache.hpp — Sharded Fixed-Budget RAM Cache for Sparse Lookup Tables
 *
 * Fixes & enhancements:
 *   - Atomic hit/miss counters (zero data race across shards).
 *   - Duplicate-key deduplication when two threads concurrently miss the same row_id.
 *   - Optional MADV_HUGEPAGE backing on Linux for lower TLB miss rate on 1-2 GB caches.
 *   - Templated cold_reader (zero std::function indirection on the hot lookup path).
 *   - Batch lookup API (`get_or_load_batch`) so callers can submit all missed rows for a
 *     token/layer in one batched io_uring O_DIRECT submission instead of serializing per row.
 */
#pragma once

#include <atomic>
#include <cstdint>
#include <cstring>
#include <deque>
#include <mutex>
#include <vector>

#ifdef __linux__
#include <sys/mman.h>
#endif

namespace obuntu_llm {

class SparseRowHotCache {
public:
    SparseRowHotCache(size_t max_bytes, size_t row_bytes, size_t num_shards = 64)
        : row_bytes_(row_bytes) {
        // Round num_shards_ to a power of two so shard lookup uses a 1-cycle bitmask instead of divq
        size_t s = 1;
        while (s < num_shards && s < (1u << 14)) s <<= 1;
        num_shards_ = s;
        shard_mask_ = num_shards_ - 1;

        size_t total_slots = (row_bytes > 0) ? (max_bytes / row_bytes) : 0;
        size_t raw_slots = (num_shards_ > 0) ? (total_slots / num_shards_) : 0;
        // Round num_sets to a power of two (4-way associative) to avoid modulo division on hot lookup
        size_t raw_sets = raw_slots / 4;
        size_t sets = 1;
        while ((sets << 1) <= raw_sets) sets <<= 1;
        num_sets_ = sets;
        set_mask_ = num_sets_ - 1;
        slots_per_shard_ = num_sets_ * 4;

        shards_.resize(num_shards_);
        for (auto &sh : shards_) {
            sh.keys.assign(slots_per_shard_, UINT64_MAX);
            sh.freq.assign(slots_per_shard_, 0);
            sh.data.resize(slots_per_shard_ * row_bytes_);
#if defined(__linux__) && defined(MADV_HUGEPAGE)
            if (sh.data.size() >= 2 * 1024 * 1024) {
                madvise(sh.data.data(), sh.data.size(), MADV_HUGEPAGE);
            }
#endif
        }
    }

    bool try_get(uint64_t row_id, void *dst) {
        uint64_t h = splitmix64(row_id);
        Shard &sh = shards_[static_cast<size_t>(h & shard_mask_)];
        size_t base = bucket_base(h);
        std::lock_guard<std::mutex> lk(sh.mu);
        for (size_t w = 0; w < 4; ++w) {
            size_t slot = base + w;
            if (sh.keys[slot] == row_id) {
                if (sh.freq[slot] < 255) sh.freq[slot]++;
                std::memcpy(dst, sh.data.data() + slot * row_bytes_, row_bytes_);
                hits_.fetch_add(1, std::memory_order_relaxed);
                return true;
            }
        }
        return false;
    }

    void insert(uint64_t row_id, const void *src) {
        uint64_t h = splitmix64(row_id);
        Shard &sh = shards_[static_cast<size_t>(h & shard_mask_)];
        size_t base = bucket_base(h);
        std::lock_guard<std::mutex> lk(sh.mu);
        /* Deduplicate if another thread already inserted row_id while we were reading disk */
        for (size_t w = 0; w < 4; ++w) {
            size_t slot = base + w;
            if (sh.keys[slot] == row_id) {
                if (sh.freq[slot] < 255) sh.freq[slot]++;
                return;
            }
        }
        size_t victim = base;
        uint8_t min_f = 255;
        for (size_t w = 0; w < 4; ++w) {
            size_t slot = base + w;
            if (sh.keys[slot] == UINT64_MAX) { victim = slot; break; }
            if (sh.freq[slot] < min_f) { min_f = sh.freq[slot]; victim = slot; }
            if (sh.freq[slot] > 1) sh.freq[slot] >>= 1;
        }
        sh.keys[victim] = row_id;
        sh.freq[victim] = 1;
        std::memcpy(sh.data.data() + victim * row_bytes_, src, row_bytes_);
    }

    template <typename ColdReader>
    bool get_or_load(uint64_t row_id, void *dst, ColdReader &&cold_reader) {
        if (try_get(row_id, dst)) return true;
        cold_reader(row_id, dst);
        insert(row_id, dst);
        misses_.fetch_add(1, std::memory_order_relaxed);
        return false;
    }

    /*
     * Batched lookup: fills RAM hits immediately, collects all misses, invokes
     * `batch_cold_reader(missed_row_ids, missed_dst_ptrs)` once (ideal for io_uring
     * O_DIRECT), then inserts all loaded rows. Returns number of RAM hits.
     */
    template <typename BatchColdReader>
    size_t get_or_load_batch(
        const uint64_t *row_ids,
        uint8_t *dst_contiguous,
        size_t count,
        BatchColdReader &&batch_cold_reader
    ) {
        std::vector<uint64_t> miss_ids;
        std::vector<void *> miss_dsts;
        miss_ids.reserve(count);
        miss_dsts.reserve(count);
        size_t n_hits = 0;

        for (size_t i = 0; i < count; ++i) {
            uint8_t *dst = dst_contiguous + i * row_bytes_;
            if (try_get(row_ids[i], dst)) {
                n_hits++;
            } else {
                miss_ids.push_back(row_ids[i]);
                miss_dsts.push_back(dst);
            }
        }
        if (!miss_ids.empty()) {
            batch_cold_reader(miss_ids, miss_dsts);
            for (size_t i = 0; i < miss_ids.size(); ++i) {
                insert(miss_ids[i], miss_dsts[i]);
            }
            misses_.fetch_add(miss_ids.size(), std::memory_order_relaxed);
        }
        return n_hits;
    }

    uint64_t hits() const { return hits_.load(std::memory_order_relaxed); }
    uint64_t misses() const { return misses_.load(std::memory_order_relaxed); }
    double hit_rate() const {
        uint64_t h = hits(), m = misses();
        uint64_t tot = h + m;
        return (tot > 0) ? (static_cast<double>(h) / static_cast<double>(tot)) : 0.0;
    }

private:
    struct alignas(64) Shard {
        std::mutex mu;
        std::vector<uint64_t> keys;
        std::vector<uint8_t> freq;
        std::vector<uint8_t> data;
    };

    inline size_t bucket_base(uint64_t h) const {
        return static_cast<size_t>((h >> 12) & set_mask_) << 2;
    }

    static uint64_t splitmix64(uint64_t x) {
        x += 0x9e3779b97f4a7c15ULL;
        x = (x ^ (x >> 30)) * 0xbf58476d1ce4e5b9ULL;
        x = (x ^ (x >> 27)) * 0x94d049bb133111ebULL;
        return x ^ (x >> 31);
    }

    size_t row_bytes_;
    size_t num_shards_;
    size_t shard_mask_;
    size_t num_sets_;
    size_t set_mask_;
    size_t slots_per_shard_;
    std::deque<Shard> shards_;
    std::atomic<uint64_t> hits_{0};
    std::atomic<uint64_t> misses_{0};
};

} /* namespace obuntu_llm */
