// Captura los instantes de subida y bajada de un pin con el hardware del MCPWM.
#include <stdio.h>
#include <string.h>

#include "driver/gpio.h"
#include "driver/mcpwm_cap.h"
#include "esp_attr.h"
#include "freertos/FreeRTOS.h"
#include "freertos/task.h"
#include "hal/gpio_ll.h"
#include "pinmon_internal.h"

#define MAX_EDGES 200
#define TIMEOUT_MS 3000

static DRAM_ATTR uint32_t ticks[MAX_EDGES];
static DRAM_ATTR char levels[MAX_EDGES + 1];
static volatile int count;
static int capture_pin;

static bool IRAM_ATTR on_edge(mcpwm_cap_channel_handle_t channel,
                              const mcpwm_capture_event_data_t *event, void *arg)
{
    int i = count;
    if (i < MAX_EDGES) {
        ticks[i] = event->cap_value;
        levels[i] = event->cap_edge == MCPWM_CAP_EDGE_POS ? '1' : '0';
        count = i + 1;
    } else {
        // Lleno: cortar la entrada evita que una senal muy rapida sature el procesador.
        gpio_ll_input_disable(&GPIO, capture_pin);
    }
    return false;
}

static void send_result(int pin, uint32_t resolution, int total)
{
    // 200 flancos de hasta 10 caracteres mas los niveles caben de sobra.
    static char out[3072];
    levels[total] = '\0';
    int len = snprintf(out, sizeof(out), "{\"evt\":\"capture\",\"pin\":%d,\"res\":%lu,\"levels\":\"%s\",\"edges\":[",
                       pin, (unsigned long)resolution, levels);
    for (int i = 0; i < total; i++) {
        // Relativo al primer flanco; la resta sin signo tolera el desborde del contador.
        len += snprintf(out + len, sizeof(out) - len, "%s%lu", i ? "," : "",
                        (unsigned long)(ticks[i] - ticks[0]));
    }
    snprintf(out + len, sizeof(out) - len, "]}");
    pinmon_send_line(out);
}

// El pin conserva su configuracion: sirve tambien para medir una salida propia.
void pinmon_capture(int pin)
{
    mcpwm_cap_timer_handle_t timer = NULL;
    mcpwm_cap_channel_handle_t channel = NULL;
    mcpwm_capture_timer_config_t timer_cfg = {.group_id = 0, .clk_src = MCPWM_CAPTURE_CLK_SRC_DEFAULT};
    mcpwm_capture_channel_config_t channel_cfg = {
        .gpio_num = pin,
        .prescale = 1,
        .flags = {.pos_edge = 1, .neg_edge = 1},
    };
    mcpwm_capture_event_callbacks_t callbacks = {.on_cap = on_edge};
    uint32_t resolution = 0;

    count = 0;
    capture_pin = pin;
    bool ok = mcpwm_new_capture_timer(&timer_cfg, &timer) == ESP_OK &&
              mcpwm_capture_timer_get_resolution(timer, &resolution) == ESP_OK &&
              mcpwm_new_capture_channel(timer, &channel_cfg, &channel) == ESP_OK &&
              mcpwm_capture_channel_register_event_callbacks(channel, &callbacks, NULL) == ESP_OK &&
              mcpwm_capture_channel_enable(channel) == ESP_OK &&
              mcpwm_capture_timer_enable(timer) == ESP_OK &&
              mcpwm_capture_timer_start(timer) == ESP_OK;

    for (int waited = 0; ok && count < MAX_EDGES && waited < TIMEOUT_MS; waited += 10) {
        vTaskDelay(pdMS_TO_TICKS(10));
    }

    if (channel) {
        mcpwm_capture_channel_disable(channel);
        mcpwm_del_capture_channel(channel);
    }
    if (timer) {
        mcpwm_capture_timer_stop(timer);
        mcpwm_capture_timer_disable(timer);
        mcpwm_del_capture_timer(timer);
    }
    gpio_input_enable(pin);

    if (ok) {
        send_result(pin, resolution, count);
    } else {
        pinmon_send_line("{\"evt\":\"error\",\"msg\":\"no se pudo iniciar la captura\"}");
    }
}
