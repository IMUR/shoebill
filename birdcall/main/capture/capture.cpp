// SPDX-License-Identifier: MIT
#include "capture.h"

#include <algorithm>
#include <string.h>

#include "driver/i2s_pdm.h"
#include "esp_heap_caps.h"
#include "esp_log.h"
#include "esp_memory_utils.h"
#include "esp_timer.h"
#include "freertos/FreeRTOS.h"
#include "freertos/semphr.h"
#include "freertos/task.h"

#include "../../PdmCapture.h"
#include "../../pcm_scale.h"

namespace birdcall::capture {
namespace {

constexpr char TAG[] = "capture";
constexpr uint32_t kPdmClockHz = 3072000;
constexpr uint32_t kPcmSampleRate = 48000;
constexpr size_t kReadBytes = 8192;
constexpr size_t kMaxRawWords = kReadBytes / 2;
constexpr size_t kMaxPcmSamples = 1024;
constexpr size_t kOrderWindowWords = 2048;
// Power of two: 524,288 samples * 2 bytes = 1 MiB, 10.922 s at 48 kHz.
constexpr size_t kRingSamples = 524288;
constexpr size_t kRingMask = kRingSamples - 1;

i2s_chan_handle_t s_rx = nullptr;
TaskHandle_t s_task = nullptr;
SemaphoreHandle_t s_ring_lock = nullptr;
volatile bool s_running = false;
volatile bool s_stop_requested = false;
bool s_channel_enabled = false;

uint8_t* s_bytes = nullptr;
uint16_t* s_words = nullptr;
int32_t* s_filter_out = nullptr;
int16_t* s_pcm = nullptr;
int16_t* s_ring = nullptr;
uint16_t* s_order_words = nullptr;
pdmsw::Decimator* s_decimator = nullptr;

// Single producer / single consumer, both under s_ring_lock while touching
// samples or indices. Indices are absolute modulo 2^32.
uint32_t s_write = 0;
uint32_t s_read = 0;
uint16_t s_gain_q8 = kDefaultGainQ8;

uint32_t s_dma_overruns = 0;
uint64_t s_produced_samples = 0;
uint64_t s_dropped_samples = 0;
uint64_t s_filter_process_us = 0;
uint64_t s_stats_start_us = 0;
uint32_t s_raw_words_per_second = 0;
uint8_t s_stride = 2;
bool s_order_decided = false;

bool IRAM_ATTR on_queue_overrun(i2s_chan_handle_t, i2s_event_data_t*, void*) {
    __atomic_fetch_add(&s_dma_overruns, 1u, __ATOMIC_RELAXED);
    return false;
}

void ring_write(const int16_t* samples, size_t count) {
    xSemaphoreTake(s_ring_lock, portMAX_DELAY);
    const uint32_t write = s_write;
    const uint32_t read = s_read;
    const uint32_t used = write - read;
    const uint32_t free_samples = kRingSamples - used;
    if (count > free_samples) {
        const uint32_t drop = uint32_t(count) - free_samples;
        s_read = read + drop;  // Drop oldest; preserve absolute sample time.
        s_dropped_samples += drop;
    }
    for (size_t i = 0; i < count; ++i) s_ring[(write + i) & kRingMask] = samples[i];
    s_write = write + uint32_t(count);
    s_produced_samples += count;
    xSemaphoreGive(s_ring_lock);
}

void free_allocations() {
    free(s_bytes);
    free(s_words);
    free(s_filter_out);
    free(s_pcm);
    free(s_ring);
    free(s_order_words);
    free(s_decimator);
    s_bytes = nullptr;
    s_words = nullptr;
    s_filter_out = nullptr;
    s_pcm = nullptr;
    s_ring = nullptr;
    s_order_words = nullptr;
    s_decimator = nullptr;
}

void capture_task(void*) {
    pdmsw::WordRateDetector rate_detector;
    pdmsw::WordFramer framer;
    framer.stride = s_stride;
    uint32_t read_chunks = 0;
    size_t order_word_count = 0;
    uint64_t rate_window_start = 0;
    uint64_t rate_window_words = 0;
    pdmsw::init(s_decimator, false);
    ESP_LOGI(TAG, "started: PDM 3.072 MHz GPIO7/25, PCM 48 kHz, ring=%u samples in %s",
             (unsigned)kRingSamples, esp_ptr_external_ram(s_ring) ? "PSRAM" : "INTERNAL (ERROR)");

    while (!s_stop_requested) {
        size_t got = 0;
        const esp_err_t result = i2s_channel_read(s_rx, s_bytes, kReadBytes, &got, pdMS_TO_TICKS(100));
        const uint64_t now = uint64_t(esp_timer_get_time());
        if (s_stop_requested) break;
        if (result != ESP_OK && result != ESP_ERR_TIMEOUT) {
            ESP_LOGW(TAG, "I2S read failed: %s", esp_err_to_name(result));
            vTaskDelay(pdMS_TO_TICKS(10));
            continue;
        }
        if (!got) continue;
        if (!rate_window_start) rate_window_start = now;
        if (now - rate_window_start >= 1000000) {
            s_raw_words_per_second = uint32_t(rate_window_words * 1000000ULL / (now - rate_window_start));
            rate_window_words = 0;
            rate_window_start = now;
        }

        const size_t raw_count = framer.unpack(s_bytes, got, s_words);
        rate_window_words += raw_count;
        const uint8_t detected = rate_detector.observe(
            raw_count, now, kPcmSampleRate * pdmsw::kWordsPerSample,
            __atomic_load_n(&s_dma_overruns, __ATOMIC_RELAXED));
        if (detected && detected != s_stride) {
            s_stride = detected;
            framer.stride = detected;
            framer.secondOfPair = false;
            pdmsw::init(s_decimator, false);
            s_order_decided = false;
            order_word_count = 0;
            read_chunks = 0;
            ESP_LOGI(TAG, "stride latched to %u from arrival rate", (unsigned)s_stride);
        }
        framer.stride = s_stride;
        const size_t clean_count = framer.compact(s_words, raw_count);
        ++read_chunks;

        if (!s_order_decided) {
            const size_t copy = std::min(clean_count, kOrderWindowWords - order_word_count);
            memcpy(s_order_words + order_word_count, s_words, copy * sizeof(uint16_t));
            order_word_count += copy;
        }
        if (!s_order_decided && order_word_count >= 256 && (read_chunks % 8) == 0) {
            const pdmsw::BitOrderResult order = pdmsw::detectBitOrder(s_decimator, s_order_words, order_word_count);
            order_word_count = 0;
            if (order != pdmsw::ORDER_UNDECIDED) {
                s_order_decided = true;
                ESP_LOGI(TAG, "bit order latched: %s", s_decimator->lsbFirst ? "LSB" : "MSB");
            }
        }

        size_t position = 0;
        uint64_t filter_elapsed = 0;
        while (position < clean_count) {
            const size_t take = std::min<size_t>(2048, clean_count - position);
            const uint64_t filter_start = uint64_t(esp_timer_get_time());
            const size_t produced = pdmsw::process(
                s_decimator, s_words + position, take, s_filter_out, kMaxPcmSamples);
            filter_elapsed += uint64_t(esp_timer_get_time()) - filter_start;
            const uint32_t gain_q20 = gain_q8_to_q20(s_gain_q8);
            for (size_t i = 0; i < produced; ++i) {
                s_pcm[i] = filter_out_to_pcm16(s_filter_out[i], gain_q20);
            }
            ring_write(s_pcm, produced);
            position += take;
        }
        xSemaphoreTake(s_ring_lock, portMAX_DELAY);
        s_filter_process_us += filter_elapsed;
        xSemaphoreGive(s_ring_lock);
    }

    if (s_channel_enabled) {
        i2s_channel_disable(s_rx);
        s_channel_enabled = false;
    }
    s_running = false;
    s_task = nullptr;
    vTaskDelete(nullptr);
}

}  // namespace

bool start(uint16_t gain_q8) {
    if (s_running) return true;
    s_gain_q8 = gain_q8;
    s_stop_requested = false;
    s_dma_overruns = 0;
    s_produced_samples = 0;
    s_dropped_samples = 0;
    s_filter_process_us = 0;
    s_stats_start_us = uint64_t(esp_timer_get_time());
    s_write = s_read = 0;
    s_stride = 2;
    s_order_decided = false;

    s_ring_lock = xSemaphoreCreateMutex();
    s_bytes = static_cast<uint8_t*>(heap_caps_malloc(kReadBytes, MALLOC_CAP_INTERNAL | MALLOC_CAP_DMA));
    s_words = static_cast<uint16_t*>(heap_caps_malloc(kMaxRawWords * sizeof(uint16_t), MALLOC_CAP_INTERNAL | MALLOC_CAP_8BIT));
    s_filter_out = static_cast<int32_t*>(heap_caps_malloc(kMaxPcmSamples * sizeof(int32_t), MALLOC_CAP_INTERNAL | MALLOC_CAP_8BIT));
    s_pcm = static_cast<int16_t*>(heap_caps_malloc(kMaxPcmSamples * sizeof(int16_t), MALLOC_CAP_INTERNAL | MALLOC_CAP_8BIT));
    s_decimator = static_cast<pdmsw::Decimator*>(heap_caps_malloc(sizeof(pdmsw::Decimator), MALLOC_CAP_INTERNAL | MALLOC_CAP_8BIT));
    s_ring = static_cast<int16_t*>(heap_caps_malloc(kRingSamples * sizeof(int16_t), MALLOC_CAP_SPIRAM | MALLOC_CAP_8BIT));
    s_order_words = static_cast<uint16_t*>(heap_caps_malloc(kOrderWindowWords * sizeof(uint16_t), MALLOC_CAP_INTERNAL | MALLOC_CAP_8BIT));
    if (!s_ring_lock || !s_bytes || !s_words || !s_filter_out || !s_pcm || !s_decimator || !s_ring || !s_order_words) {
        ESP_LOGE(TAG, "allocation failed");
        free_allocations();
        if (s_ring_lock) vSemaphoreDelete(s_ring_lock);
        s_ring_lock = nullptr;
        return false;
    }

    i2s_chan_config_t channel_config = I2S_CHANNEL_DEFAULT_CONFIG(I2S_NUM_0, I2S_ROLE_MASTER);
    channel_config.dma_desc_num = 8;
    channel_config.dma_frame_num = 1024;
    esp_err_t error = i2s_new_channel(&channel_config, nullptr, &s_rx);
    if (error != ESP_OK) {
        ESP_LOGE(TAG, "i2s_new_channel: %s", esp_err_to_name(error));
        stop();
        return false;
    }

    i2s_pdm_rx_config_t pdm_config = {};
    pdm_config.clk_cfg = I2S_PDM_RX_CLK_DEFAULT_CONFIG(kPdmClockHz);
    pdm_config.slot_cfg = I2S_PDM_RX_SLOT_RAW_FMT_DEFAULT_CONFIG(I2S_DATA_BIT_WIDTH_16BIT, I2S_SLOT_MODE_MONO);
    pdm_config.slot_cfg.slot_mask = I2S_PDM_SLOT_LEFT;
    pdm_config.gpio_cfg.clk = GPIO_NUM_7;
    pdm_config.gpio_cfg.din = GPIO_NUM_25;
    error = i2s_channel_init_pdm_rx_mode(s_rx, &pdm_config);
    if (error == ESP_OK) {
        i2s_event_callbacks_t callbacks = {};
        callbacks.on_recv_q_ovf = on_queue_overrun;
        error = i2s_channel_register_event_callback(s_rx, &callbacks, nullptr);
    }
    if (error == ESP_OK) error = i2s_channel_enable(s_rx);
    if (error != ESP_OK) {
        ESP_LOGE(TAG, "I2S setup failed: %s", esp_err_to_name(error));
        stop();
        return false;
    }
    s_channel_enabled = true;

    s_running = true;
    if (xTaskCreate(capture_task, "pdm_capture", 8192, nullptr, 6, &s_task) != pdPASS) {
        ESP_LOGE(TAG, "capture task creation failed");
        stop();
        return false;
    }
    return true;
}

void stop() {
    s_stop_requested = true;
    // The capture task disables I2S after its bounded read returns. Only setup
    // failure before task creation leaves the channel for us to disable here.
    const bool had_task = s_task != nullptr;
    if (!had_task && s_rx && s_channel_enabled) {
        i2s_channel_disable(s_rx);
        s_channel_enabled = false;
    }
    for (int waited = 0; s_task; ++waited) {
        if (waited && (waited % 100) == 0) ESP_LOGW(TAG, "waiting for capture task to stop");
        vTaskDelay(pdMS_TO_TICKS(10));
    }
    // Never time out into cleanup with a live producer: that would free I2S,
    // filter, ring and mutex objects the task could still be using.
    s_running = false;
    if (s_rx) {
        i2s_del_channel(s_rx);
        s_rx = nullptr;
    }
    free_allocations();
    if (s_ring_lock) {
        vSemaphoreDelete(s_ring_lock);
        s_ring_lock = nullptr;
    }
}

bool running() { return s_running; }

size_t read(int16_t* out, size_t max_samples, uint32_t* first_sample, uint32_t wait_ms) {
    if (!s_running || !out || !max_samples) return 0;
    const TickType_t deadline = xTaskGetTickCount() + pdMS_TO_TICKS(wait_ms);
    while (true) {
        xSemaphoreTake(s_ring_lock, portMAX_DELAY);
        const uint32_t read_index = s_read;
        const uint32_t available = s_write - read_index;
        if (available) {
            const size_t count = std::min(max_samples, size_t(available));
            *first_sample = read_index;
            for (size_t i = 0; i < count; ++i) out[i] = s_ring[(read_index + i) & kRingMask];
            s_read = read_index + uint32_t(count);
            xSemaphoreGive(s_ring_lock);
            return count;
        }
        xSemaphoreGive(s_ring_lock);
        if (wait_ms == 0 || xTaskGetTickCount() >= deadline) return 0;
        vTaskDelay(1);
    }
}

void flush_and_reset_stats() {
    if (!s_ring_lock) return;
    xSemaphoreTake(s_ring_lock, portMAX_DELAY);
    s_read = s_write;
    s_produced_samples = 0;
    s_dropped_samples = 0;
    s_filter_process_us = 0;
    s_stats_start_us = uint64_t(esp_timer_get_time());
    xSemaphoreGive(s_ring_lock);
}

Stats stats() {
    Stats result;
    if (!s_ring_lock) return result;
    xSemaphoreTake(s_ring_lock, portMAX_DELAY);
    result.produced_samples = s_produced_samples;
    result.dropped_samples = s_dropped_samples;
    result.filter_process_us = s_filter_process_us;
    result.wall_us = uint64_t(esp_timer_get_time()) - s_stats_start_us;
    xSemaphoreGive(s_ring_lock);
    result.dma_overruns = __atomic_load_n(&s_dma_overruns, __ATOMIC_RELAXED);
    result.measured_raw_words_per_second = s_raw_words_per_second;
    result.stride = s_stride;
    result.order_decided = s_order_decided;
    result.lsb_first = s_decimator ? s_decimator->lsbFirst : false;
    result.filter_cpu_percent = result.wall_us ? 100.0 * double(result.filter_process_us) / double(result.wall_us) : 0.0;
    return result;
}

}  // namespace birdcall::capture
