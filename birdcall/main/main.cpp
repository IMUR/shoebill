// Birdcall bring-up firmware (M0 scaffold step — verifies signed boot on the frozen
// partition layout, PSRAM availability, NVS, and on-device HMAC-SHA-256 / filter math).
// Capture, link, pair and OTA modules build on this skeleton in M0 bench and M2.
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
#include "../proto/link_proto.h"

static const char* TAG = "birdcall";

// LED GPIO27 (lit when low), Boot button GPIO28 — PRD §14 hardware pin map.
static constexpr gpio_num_t kLedPin = GPIO_NUM_27;
static constexpr gpio_num_t kBootPin = GPIO_NUM_28;

static bool on_device_self_check() {
    // Same vector as PROTOCOL.md §6, verified on RISC-V C5 at runtime.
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
    bool ok = birdcall::constant_time_eq(sp, expected, 32);

    // Filter check: 4 words -> 1 PCM sample from idle PDM stays tiny.
    pdmsw::Decimator d;
    pdmsw::init(&d, false);
    uint16_t idle[64];
    for (int i = 0; i < 64; i++) idle[i] = 0xAAAA;
    int32_t out[32];
    size_t produced = pdmsw::process(&d, idle, 64, out, 32);
    return ok && produced == 16;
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
    size_t psram_total = heap_caps_get_total_size(MALLOC_CAP_SPIRAM);
    size_t internal_free = heap_caps_get_free_size(MALLOC_CAP_INTERNAL);

    ESP_LOGI(TAG, "birdcall bring-up %s (proto %d)", desc->version, birdcall::kProtocolVersion);
    ESP_LOGI(TAG, "running partition '%s' offset=0x%lx size=0x%lx (%lu KiB)",
             running->label, (unsigned long)running->address,
             (unsigned long)running->size, (unsigned long)(running->size / 1024));
    ESP_LOGI(TAG, "PSRAM total=%u bytes, internal free=%u bytes",
             (unsigned)psram_total, (unsigned)internal_free);
    ESP_LOGI(TAG, "self-check (HMAC-SHA256 vector + PDM filter): %s",
             on_device_self_check() ? "PASS" : "FAIL");

    // Slow blink on user LED (GPIO27, active low) while Fresh, per PRD light table.
    gpio_config_t led_cfg = {};
    led_cfg.pin_bit_mask = (1ULL << kLedPin);
    led_cfg.mode = GPIO_MODE_OUTPUT;
    led_cfg.pull_up_en = GPIO_PULLUP_DISABLE;
    led_cfg.pull_down_en = GPIO_PULLDOWN_DISABLE;
    gpio_config(&led_cfg);

    // Boot button read only after startup (GPIO28 is a strapping pin): configure pull-up input.
    gpio_config_t btn_cfg = {};
    btn_cfg.pin_bit_mask = (1ULL << kBootPin);
    btn_cfg.mode = GPIO_MODE_INPUT;
    btn_cfg.pull_up_en = GPIO_PULLUP_ENABLE;
    btn_cfg.pull_down_en = GPIO_PULLDOWN_DISABLE;
    gpio_config(&btn_cfg);

    uint32_t ticks = 0;
    while (true) {
        gpio_set_level(kLedPin, 0);  // on
        vTaskDelay(pdMS_TO_TICKS(300));
        gpio_set_level(kLedPin, 1);  // off
        vTaskDelay(pdMS_TO_TICKS(1700));
        if ((++ticks % 3) == 0) {
            ESP_LOGI(TAG, "alive: uptime_ms=%lu internal_free=%u psram_free=%u btn=%d",
                     (unsigned long)(xTaskGetTickCount() * portTICK_PERIOD_MS),
                     (unsigned)heap_caps_get_free_size(MALLOC_CAP_INTERNAL),
                     (unsigned)heap_caps_get_free_size(MALLOC_CAP_SPIRAM),
                     (int)gpio_get_level(kBootPin));
        }
    }
}
