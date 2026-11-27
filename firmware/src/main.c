// Firmware de pruebas: la app de escritorio controla los pines.
#include "pinmon.h"

void app_main(void)
{
    ESP_ERROR_CHECK(pinmon_start());
}
