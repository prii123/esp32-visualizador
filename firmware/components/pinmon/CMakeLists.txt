idf_component_register(SRCS "pinmon.c" "capture.c" "observer.c"
                       INCLUDE_DIRS "include"
                       REQUIRES driver esp_adc esp_driver_mcpwm hal soc vfs json esp_timer)
