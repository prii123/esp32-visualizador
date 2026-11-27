idf_component_register(SRCS "pinmon.c" "capture.c"
                       INCLUDE_DIRS "include"
                       REQUIRES driver esp_adc esp_driver_mcpwm hal json esp_timer)
