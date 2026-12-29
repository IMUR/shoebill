// SPDX-License-Identifier: MIT
#include "bench.h"

#ifndef CONFIG_BIRDCALL_RELEASE

#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "esp_event.h"
#include "esp_log.h"
#include "esp_netif.h"
#include "esp_timer.h"
#include "esp_wifi.h"
#include "freertos/FreeRTOS.h"
#include "freertos/task.h"
#include "lwip/inet.h"
#include "lwip/sockets.h"

#include "../capture/capture.h"
#include "../../pcm_scale.h"
#include "../../proto/link_proto.h"

namespace birdcall::bench {
namespace {

constexpr char TAG[] = "bench";
constexpr size_t kAudioChunkSamples = 512;

volatile bool s_connected = false;
volatile bool s_target_set = false;
volatile uint32_t s_target_generation = 0;
bool s_wifi_configured = false;
uint64_t s_next_wifi_reconnect_us = 0;
uint32_t s_target_ip = 0;
uint16_t s_target_port = 0;
int16_t s_audio[kAudioChunkSamples];
uint8_t s_payload[4 + kAudioChunkSamples * 2];
uint8_t s_frame[4 + sizeof(s_payload)];

void on_wifi_event(void*, esp_event_base_t base, int32_t id, void* data) {
    if (base == WIFI_EVENT && id == WIFI_EVENT_STA_DISCONNECTED) {
        const auto* event = static_cast<wifi_event_sta_disconnected_t*>(data);
        s_connected = false;
        ESP_LOGW(TAG, "Wi-Fi disconnected, reason=%u", (unsigned)event->reason);
    }
}

void on_ip_event(void*, esp_event_base_t base, int32_t id, void* data) {
    if (base == IP_EVENT && id == IP_EVENT_STA_GOT_IP) {
        const auto* event = static_cast<ip_event_got_ip_t*>(data);
        s_connected = true;
        s_next_wifi_reconnect_us = 0;
        ESP_LOGI(TAG, "Wi-Fi connected: " IPSTR, IP2STR(&event->ip_info.ip));
    }
}

char* next_token(char** cursor) {
    char* p = *cursor;
    while (*p == ' ' || *p == '\t' || *p == '\r' || *p == '\n') ++p;
    if (!*p) {
        *cursor = p;
        return nullptr;
    }
    char* token = nullptr;
    if (*p == '"') {
        token = ++p;
        while (*p && *p != '"') ++p;
        if (*p == '"') *p++ = '\0';
    } else {
        token = p;
        while (*p && *p != ' ' && *p != '\t' && *p != '\r' && *p != '\n') ++p;
        if (*p) *p++ = '\0';
    }
    *cursor = p;
    return token;
}

void print_help() {
    printf("Commands:\n");
    printf("  wifi \"SSID\" \"PASSWORD\" [CHANNEL]   join Wi-Fi (credentials stay in RAM)\n");
    printf("  stream IPV4 PORT          send protocol-v1 AUDIO frames\n");
    printf("  scan                      list nearby Wi-Fi security modes\n");
    printf("  stats                     show capture measurements\n");
    printf("Passwords are never logged.\n");
    fflush(stdout);
}

void print_stats() {
    const capture::Stats s = capture::stats();
    printf("capture raw_w/s=%lu stride=%u order=%s dma_overruns=%lu dropped=%llu produced=%llu filter_cpu=%.3f%%\n",
           (unsigned long)s.measured_raw_words_per_second, (unsigned)s.stride,
           s.order_decided ? (s.lsb_first ? "LSB" : "MSB") : "undecided",
           (unsigned long)s.dma_overruns, (unsigned long long)s.dropped_samples,
           (unsigned long long)s.produced_samples, s.filter_cpu_percent);
    fflush(stdout);
}

void handle_command(char* line) {
    char* cursor = line;
    const char* command = next_token(&cursor);
    if (!command) return;
    if (strcmp(command, "help") == 0) {
        print_help();
        return;
    }
    if (strcmp(command, "stats") == 0) {
        print_stats();
        return;
    }
    if (strcmp(command, "scan") == 0) {
        wifi_scan_config_t scan = {};
        const esp_err_t error = esp_wifi_scan_start(&scan, true);
        if (error != ESP_OK) {
            printf("Scan failed: %s\n", esp_err_to_name(error));
        } else {
            uint16_t count = 10;
            wifi_ap_record_t records[10];
            if (esp_wifi_scan_get_ap_records(&count, records) == ESP_OK) {
                for (uint16_t i = 0; i < count; ++i) {
                    printf("  %s rssi=%d auth=%u channel=%u\n", records[i].ssid,
                           records[i].rssi, (unsigned)records[i].authmode, (unsigned)records[i].primary);
                }
            }
        }
        fflush(stdout);
        return;
    }
    if (strcmp(command, "wifi") == 0) {
        const char* ssid = next_token(&cursor);
        const char* password = next_token(&cursor);
        const char* channel_text = next_token(&cursor);
        if (!ssid || !password || strlen(ssid) > 31 || strlen(password) > 63) {
            printf("Use: wifi \"SSID\" \"PASSWORD\" (empty password is allowed)\n");
            fflush(stdout);
            return;
        }
        wifi_config_t config = {};
        memcpy(config.sta.ssid, ssid, strlen(ssid));
        memcpy(config.sta.password, password, strlen(password));
        config.sta.threshold.authmode = *password ? WIFI_AUTH_WPA_WPA2_PSK : WIFI_AUTH_OPEN;
        if (channel_text) config.sta.channel = uint8_t(strtol(channel_text, nullptr, 10));
        config.sta.pmf_cfg.capable = true;
        config.sta.pmf_cfg.required = false;
        s_connected = false;
        const esp_err_t error = esp_wifi_set_config(WIFI_IF_STA, &config);
        if (error == ESP_OK) {
            esp_wifi_disconnect();
            esp_wifi_connect();
            s_wifi_configured = true;
            s_next_wifi_reconnect_us = uint64_t(esp_timer_get_time()) + 3000000;
            printf("Joining Wi-Fi SSID '%s' (password length %u, channel %u)...\n",
                   ssid, (unsigned)strlen(password), (unsigned)config.sta.channel);
        } else {
            printf("Wi-Fi setup failed: %s\n", esp_err_to_name(error));
        }
        memset(&config, 0, sizeof(config));
        fflush(stdout);
        return;
    }
    if (strcmp(command, "stream") == 0) {
        const char* ip = next_token(&cursor);
        const char* port_text = next_token(&cursor);
        if (!ip || !port_text) {
            printf("Use: stream IPV4 PORT\n");
            fflush(stdout);
            return;
        }
        const uint32_t address = inet_addr(ip);
        const long port = strtol(port_text, nullptr, 10);
        if (address == INADDR_NONE || port < 1 || port > 65535) {
            printf("Invalid IPv4 address or port\n");
            fflush(stdout);
            return;
        }
        s_target_ip = address;
        s_target_port = uint16_t(port);
        __atomic_add_fetch(&s_target_generation, 1u, __ATOMIC_RELEASE);
        s_target_set = true;
        printf("Stream target set to %s:%ld\n", ip, port);
        fflush(stdout);
        return;
    }
    printf("Unknown command. Type 'help'.\n");
    fflush(stdout);
}

void serial_task(void*) {
    char line[192];
    print_help();
    while (true) {
        if (fgets(line, sizeof(line), stdin)) {
            handle_command(line);
        } else {
            clearerr(stdin);
            vTaskDelay(pdMS_TO_TICKS(20));
        }
    }
}

bool send_all(int socket_fd, const uint8_t* bytes, size_t count) {
    size_t sent = 0;
    while (sent < count) {
        const ssize_t result = send(socket_fd, bytes + sent, count - sent, 0);
        if (result <= 0) return false;
        sent += size_t(result);
    }
    return true;
}

int connect_target() {
    const int socket_fd = socket(AF_INET, SOCK_STREAM, IPPROTO_IP);
    if (socket_fd < 0) return -1;
    const int flags = fcntl(socket_fd, F_GETFL, 0);
    if (flags < 0 || fcntl(socket_fd, F_SETFL, flags | O_NONBLOCK) != 0) {
        close(socket_fd);
        return -1;
    }
    sockaddr_in destination = {};
    destination.sin_family = AF_INET;
    destination.sin_port = htons(s_target_port);
    destination.sin_addr.s_addr = s_target_ip;
    int result = connect(socket_fd, reinterpret_cast<sockaddr*>(&destination), sizeof(destination));
    if (result != 0 && (errno == EINPROGRESS || errno == EWOULDBLOCK)) {
        fd_set writes;
        FD_ZERO(&writes);
        FD_SET(socket_fd, &writes);
        timeval timeout = {};
        timeout.tv_sec = 2;
        result = select(socket_fd + 1, nullptr, &writes, nullptr, &timeout);
        if (result > 0) {
            int socket_error = 0;
            socklen_t size = sizeof(socket_error);
            if (getsockopt(socket_fd, SOL_SOCKET, SO_ERROR, &socket_error, &size) != 0) socket_error = errno;
            result = socket_error ? -1 : 0;
        } else if (result == 0) {
            result = -1;
        }
    }
    fcntl(socket_fd, F_SETFL, flags);
    if (result != 0) {
        close(socket_fd);
        return -1;
    }
    timeval send_timeout = {};
    send_timeout.tv_sec = 2;
    setsockopt(socket_fd, SOL_SOCKET, SO_SNDTIMEO, &send_timeout, sizeof(send_timeout));
    return socket_fd;
}

void stream_connection(int socket_fd, uint32_t generation) {
    capture::flush_and_reset_stats();
    uint64_t next_stats = uint64_t(esp_timer_get_time()) + 2000000;
    ESP_LOGI(TAG, "streaming 48 kHz mono AUDIO frames");
    while (s_connected && s_target_set && generation == __atomic_load_n(&s_target_generation, __ATOMIC_ACQUIRE)) {
        uint32_t first_sample = 0;
        const size_t count = capture::read(s_audio, kAudioChunkSamples, &first_sample, 50);
        if (count) {
            uint16_t payload_len = 0;
            if (!build_audio(s_payload, sizeof(s_payload), first_sample, s_audio, uint16_t(count), payload_len)) {
                ESP_LOGE(TAG, "AUDIO encode failed");
                break;
            }
            const size_t frame_len = encode_frame(kFrameAudio, 0, s_payload, payload_len, s_frame, sizeof(s_frame));
            if (!frame_len || !send_all(socket_fd, s_frame, frame_len)) {
                ESP_LOGW(TAG, "stream send failed");
                break;
            }
        }
        const uint64_t now = uint64_t(esp_timer_get_time());
        if (now >= next_stats) {
            const capture::Stats s = capture::stats();
            ESP_LOGI(TAG, "raw_w/s=%lu stride=%u order=%s dma=%lu dropped=%llu produced=%llu filter_cpu=%.3f%%",
                     (unsigned long)s.measured_raw_words_per_second, (unsigned)s.stride,
                     s.order_decided ? (s.lsb_first ? "LSB" : "MSB") : "undec",
                     (unsigned long)s.dma_overruns, (unsigned long long)s.dropped_samples,
                     (unsigned long long)s.produced_samples, s.filter_cpu_percent);
            next_stats = now + 2000000;
        }
    }
}

}  // namespace

void start() {
    ESP_ERROR_CHECK(esp_netif_init());
    ESP_ERROR_CHECK(esp_event_loop_create_default());
    esp_netif_create_default_wifi_sta();
    wifi_init_config_t init_config = WIFI_INIT_CONFIG_DEFAULT();
    ESP_ERROR_CHECK(esp_wifi_init(&init_config));
    ESP_ERROR_CHECK(esp_wifi_set_storage(WIFI_STORAGE_RAM));
    ESP_ERROR_CHECK(esp_event_handler_register(WIFI_EVENT, WIFI_EVENT_STA_DISCONNECTED, on_wifi_event, nullptr));
    ESP_ERROR_CHECK(esp_event_handler_register(IP_EVENT, IP_EVENT_STA_GOT_IP, on_ip_event, nullptr));
    ESP_ERROR_CHECK(esp_wifi_set_mode(WIFI_MODE_STA));
    ESP_ERROR_CHECK(esp_wifi_start());
    xTaskCreate(serial_task, "bench_serial", 4096, nullptr, 2, nullptr);

    while (true) {
        if (s_wifi_configured && !s_connected) {
            const uint64_t now = uint64_t(esp_timer_get_time());
            if (now >= s_next_wifi_reconnect_us) {
                esp_wifi_connect();
                s_next_wifi_reconnect_us = now + 3000000;
            }
        }
        if (!s_connected || !s_target_set) {
            vTaskDelay(pdMS_TO_TICKS(100));
            continue;
        }
        if (!capture::running()) {
            if (!capture::start(kDefaultGainQ8)) {
                ESP_LOGE(TAG, "capture failed to start");
                vTaskDelay(pdMS_TO_TICKS(1000));
                continue;
            }
            // Let rate/bit-order detection settle before the measured stream.
            vTaskDelay(pdMS_TO_TICKS(1000));
        }
        const uint32_t generation = __atomic_load_n(&s_target_generation, __ATOMIC_ACQUIRE);
        const int socket_fd = connect_target();
        if (socket_fd < 0) {
            vTaskDelay(pdMS_TO_TICKS(1000));
            continue;
        }
        ESP_LOGI(TAG, "desktop connected");
        stream_connection(socket_fd, generation);
        close(socket_fd);
        vTaskDelay(pdMS_TO_TICKS(500));
    }
}

}  // namespace birdcall::bench

#endif  // CONFIG_BIRDCALL_RELEASE
