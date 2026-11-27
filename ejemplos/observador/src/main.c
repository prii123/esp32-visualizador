// Programa de ejemplo observado desde la app. Funciona sin cablear nada;
// con un cable 23-22 veras al GPIO 22 seguir al 23.
#include <stdio.h>

#include "driver/gpio.h"
#include "driver/ledc.h"
#include "esp_adc/adc_oneshot.h"
#include "freertos/FreeRTOS.h"
#include "freertos/task.h"
#include "pinmon.h"

#define LED 2
#define SALIDA 23
#define ENTRADA 22
#define MOTOR 4
#define SENSOR 34
#define SENSOR_CANAL ADC_CHANNEL_6 // GPIO 34

static void configurar(adc_oneshot_unit_handle_t *adc)
{
    gpio_set_direction(LED, GPIO_MODE_OUTPUT);
    gpio_set_direction(SALIDA, GPIO_MODE_OUTPUT);
    gpio_set_direction(ENTRADA, GPIO_MODE_INPUT);
    gpio_set_pull_mode(ENTRADA, GPIO_PULLDOWN_ONLY);

    ledc_timer_config_t timer = {
        .speed_mode = LEDC_LOW_SPEED_MODE,
        .duty_resolution = LEDC_TIMER_10_BIT,
        .timer_num = LEDC_TIMER_0,
        .freq_hz = 1000,
        .clk_cfg = LEDC_AUTO_CLK,
    };
    ledc_channel_config_t canal = {
        .gpio_num = MOTOR,
        .speed_mode = LEDC_LOW_SPEED_MODE,
        .channel = LEDC_CHANNEL_0,
        .timer_sel = LEDC_TIMER_0,
    };
    ESP_ERROR_CHECK(ledc_timer_config(&timer));
    ESP_ERROR_CHECK(ledc_channel_config(&canal));

    adc_oneshot_unit_init_cfg_t unidad = {.unit_id = ADC_UNIT_1};
    adc_oneshot_chan_cfg_t entrada = {.atten = ADC_ATTEN_DB_12, .bitwidth = ADC_BITWIDTH_DEFAULT};
    ESP_ERROR_CHECK(adc_oneshot_new_unit(&unidad, adc));
    ESP_ERROR_CHECK(adc_oneshot_config_channel(*adc, SENSOR_CANAL, &entrada));
}

void app_main(void)
{
    adc_oneshot_unit_handle_t adc;
    configurar(&adc);

    ESP_ERROR_CHECK(pinmon_start_observer());
    pinmon_watch(LED, "led");
    pinmon_watch(SALIDA, "bomba");
    pinmon_watch(ENTRADA, "boya");
    pinmon_watch(MOTOR, "motor");
    pinmon_watch(SENSOR, "sensor");

    int porcentaje = 0;
    for (;;) {
        pinmon_step("encender");
        gpio_set_level(LED, 1);
        gpio_set_level(SALIDA, 1);
        vTaskDelay(pdMS_TO_TICKS(300));

        pinmon_step("leer sensor");
        int crudo = 0;
        if (adc_oneshot_read(adc, SENSOR_CANAL, &crudo) == ESP_OK) {
            pinmon_report_mv(SENSOR, crudo * 3300 / 4095);
        }
        vTaskDelay(pdMS_TO_TICKS(100));

        pinmon_step("apagar");
        gpio_set_level(LED, 0);
        gpio_set_level(SALIDA, 0);
        vTaskDelay(pdMS_TO_TICKS(300));

        pinmon_step("ajustar motor");
        porcentaje = (porcentaje + 10) % 110;
        ledc_set_duty(LEDC_LOW_SPEED_MODE, LEDC_CHANNEL_0, porcentaje * 1023 / 100);
        ledc_update_duty(LEDC_LOW_SPEED_MODE, LEDC_CHANNEL_0);
        printf("ciclo del motor: %d %%\n", porcentaje);
        vTaskDelay(pdMS_TO_TICKS(200));
    }
}
