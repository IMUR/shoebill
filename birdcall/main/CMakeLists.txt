set(BIRDCALL_SOURCES
    "main.cpp"
    "capture/capture.cpp"
    "../proto/link_proto.cpp"
    "../proto/sha256.cpp"
)
set(BIRDCALL_REQUIRES
    nvs_flash app_update esp_timer esp_system heap spi_flash esp_psram
    esp_driver_gpio esp_driver_i2s esp_app_format esp_hw_support
)

# Source-level exclusion: release images contain no USB provisioning, bench
# command parser, Wi-Fi setup or desktop reconnect loop at all.
if(NOT CONFIG_BIRDCALL_RELEASE)
    list(APPEND BIRDCALL_SOURCES "bench/bench.cpp")
    list(APPEND BIRDCALL_REQUIRES esp_wifi esp_event esp_netif lwip)
endif()

idf_component_register(
    SRCS ${BIRDCALL_SOURCES}
    INCLUDE_DIRS "." ".."
    PRIV_REQUIRES ${BIRDCALL_REQUIRES}
)
