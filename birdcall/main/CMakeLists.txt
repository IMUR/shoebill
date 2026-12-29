idf_component_register(
    SRCS "main.cpp" "../proto/link_proto.cpp" "../proto/sha256.cpp"
    INCLUDE_DIRS "." ".."
    PRIV_REQUIRES nvs_flash app_update esp_timer esp_system heap spi_flash esp_psram esp_driver_gpio esp_app_format
)
