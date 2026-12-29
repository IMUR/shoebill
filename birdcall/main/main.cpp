// Birdcall signed firmware: capture, pair, stream and update. S3 adds the real
// capture task plus a development-only USB/Wi-Fi bench streaming path.
#include <stdio.h>
#include <string.h>

#include "freertos/FreeRTOS.h"
#include "freertos/task.h"
#include "driver/gpio.h"
#include "esp_app_desc.h"
#include "esp_heap_caps.h"
#include "esp_log.h"
#include "esp_ota_ops.h"
#include "esp_system.h"
#include "nvs_flash.h"

#include "../PdmFilter.h"
#include "../pcm_scale.h"
#include "../proto/link_proto.h"
#include "capture/capture.h"
#ifndef CONFIG_BIRDCALL_RELEASE
#include "bench/bench.h"
#endif

static const char* TAG = "birdcall";
static constexpr gpio_num_t kLedPin = GPIO_NUM_27;
static constexpr gpio_num_t kBootPin = GPIO_NUM_28;

static bool on_device_self_check() {
    const uint8_t k[32] = {
        0x00,0x11,0x22,0x33,0x44,0x55,0x66,0x77,0x88,0x99,0xaa,0xbb,0xcc,0xdd,0xee,0xff,
        0x00,0x11,0x22,0x33,0x44,0x55,0x66,0x77,0x88,0x99,0xaa,0xbb,0xcc,0xdd,0xee,0xff,
    };
    const uint8_t nc[16] = {
        0xff,0xee,0xdd,0xcc,0xbb,0xaa,0x99,0x88,0x77,0x66,0x55,0x44,0x33,0x22,0x11,0x00,
    };
    const uint8_t ns[16] = {
        0x01,0x23,0x45,0x67,0x89,0xab,0xcd,0xef,0xfe,0xdc,0xba,0x98,0x76,0x54,0x32,0x10,
    };
    const uint8_t dev[6] = {0x44, 0xbd, 0x8d, 0xac, 0x92, 0x24};
    uint8_t sp[32];
    birdcall::compute_server_proof(k, nc, ns, dev, sp);
    const uint8_t expected[32] = {
        0x0f,0x2f,0xe9,0xdf,0xaf,0x83,0x39,0xd3,0xbf,0x47,0x0b,0x83,0x56,0x7a,0xa0,0x06,
        0xbd,0x73,0x07,0xda,0x87,0xe4,0xdb,0x88,0x41,0xe7,0xb0,0x5e,0x8b,0x38,0xb5,0xc3,
    };
    const bool ok = birdcall::constant_time_eq(sp, expected, 32);

    pdmsw::Decimator d;
    pdmsw::init(&d, false);
    uint16_t idle[64];
    for (int i = 0; i < 64; i++) idle[i] = 0xAAAA;
    int32_t out[32];
    const size_t produced = pdmsw::process(&d, idle, 64, out, 32);
    return ok && produced == 16;
}

static void indicator_task(void*) {
    gpio_config_t led_config = {};
    led_config.pin_bit_mask = (1ULL << kLedPin);
    led_config.mode = GPIO_MODE_OUTPUT;
    gpio_config(&led_config);
    gpio_config_t button_config = {};
    button_config.pin_bit_mask = (1ULL << kBootPin);
    button_config.mode = GPIO_MODE_INPUT;
    button_config.pull_up_en = GPIO_PULLUP_ENABLE;
    gpio_config(&button_config);
    while (true) {
        gpio_set_level(kLedPin, 0);
        vTaskDelay(pdMS_TO_TICKS(300));
        gpio_set_level(kLedPin, 1);
        vTaskDelay(pdMS_TO_TICKS(1700));
    }
}

extern "C" void app_main(void) {
    esp_err_t nvs = nvs_flash_init();
    if (nvs == ESP_ERR_NVS_NO_FREE_PAGES || nvs == ESP_ERR_NVS_NEW_VERSION_FOUND) {
        ESP_ERROR_CHECK(nvs_flash_erase());
        ESP_ERROR_CHECK(nvs_flash_init());
    } else {
        ESP_ERROR_CHECK(nvs);
    }

    const esp_app_desc_t* desc = esp_app_get_description();
    const esp_partition_t* running = esp_ota_get_running_partition();
    ESP_LOGI(TAG, "birdcall %s (proto %d, %s)", desc->version, birdcall::kProtocolVersion,
#ifdef CONFIG_BIRDCALL_RELEASE
             "release");
#else
             "S3 development");
#endif
    ESP_LOGI(TAG, "running partition '%s' offset=0x%lx size=0x%lx (%lu KiB)",
             running->label, (unsigned long)running->address,
             (unsigned long)running->size, (unsigned long)(running->size / 1024));
    ESP_LOGI(TAG, "PSRAM total=%u bytes, internal free=%u bytes",
             (unsigned)heap_caps_get_total_size(MALLOC_CAP_SPIRAM),
             (unsigned)heap_caps_get_free_size(MALLOC_CAP_INTERNAL));
    ESP_LOGI(TAG, "self-check (HMAC-SHA256 vector + PDM filter): %s",
             on_device_self_check() ? "PASS" : "FAIL");

    xTaskCreate(indicator_task, "indicator", 2048, nullptr, 1, nullptr);

#ifndef CONFIG_BIRDCALL_RELEASE
    // The bench starts capture only after Wi-Fi and the desktop target are
    // ready, so radio initialization cannot contaminate the S3 DMA baseline.
    birdcall::bench::start();  // Never returns.
#else
    if (!birdcall::capture::start(birdcall::kDefaultGainQ8)) {
        ESP_LOGE(TAG, "capture failed to start");
        while (true) vTaskDelay(pdMS_TO_TICKS(1000));
    }
    while (true) {
        const auto s = birdcall::capture::stats();
        ESP_LOGI(TAG, "capture produced=%llu dropped=%llu dma=%lu filter_cpu=%.3f%%",
                 (unsigned long long)s.produced_samples,
                 (unsigned long long)s.dropped_samples,
                 (unsigned long)s.dma_overruns, s.filter_cpu_percent);
        vTaskDelay(pdMS_TO_TICKS(6000));
    }
#endif
}
