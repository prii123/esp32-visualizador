idf_component_register(SRCS "pinmon.c"
                       INCLUDE_DIRS "include"
                       REQUIRES driver esp_adc json esp_timer)
