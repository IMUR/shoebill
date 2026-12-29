// SPDX-License-Identifier: MIT
// Raw PDM capture -> vendored software decimator -> 48 kHz signed 16-bit PCM.
#pragma once

#include <stddef.h>
#include <stdint.h>

namespace birdcall::capture {

struct Stats {
    uint64_t produced_samples = 0;
    uint64_t dropped_samples = 0;
    uint64_t filter_process_us = 0;
    uint64_t wall_us = 0;
    uint32_t dma_overruns = 0;
    uint32_t measured_raw_words_per_second = 0;
    uint8_t stride = 0;
    bool order_decided = false;
    bool lsb_first = false;
    double filter_cpu_percent = 0.0;
};

// Allocates the DMA/filter buffers in internal SRAM and a 10.9-second PCM ring
// in PSRAM. The capture task owns I2S and is the only ring producer.
bool start(uint16_t gain_q8);
// Stops the task, disables I2S clocks and releases all capture allocations.
// Safe to call only when no consumer is inside read().
void stop();
bool running();

// Single-consumer read. first_sample is the absolute sample index modulo 2^32.
// Returns 0 on timeout. Ring overflow drops the oldest samples, so the next
// first_sample jumps by exactly the number dropped and the receiver can see it.
size_t read(int16_t* out, size_t max_samples, uint32_t* first_sample, uint32_t wait_ms);

// Discard pre-stream audio and start a fresh measurement interval. Call before
// the first AUDIO frame on a new bench connection, with no active reader.
void flush_and_reset_stats();
Stats stats();

}  // namespace birdcall::capture
