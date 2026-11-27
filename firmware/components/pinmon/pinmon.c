#include "pinmon.h"
#include "pinmon_internal.h"

#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "cJSON.h"
#include "driver/gpio.h"
#include "driver/ledc.h"
#include "driver/uart.h"
#include "driver/uart_vfs.h"
#include "esp_adc/adc_cali.h"
#include "esp_adc/adc_cali_scheme.h"
#include "esp_adc/adc_oneshot.h"
#include "esp_log.h"
#include "esp_timer.h"
#include "freertos/FreeRTOS.h"
#include "freertos/semphr.h"
#include "freertos/task.h"

#define PORT UART_NUM_0
#define LINE_MAX_LEN 128

#define ADC_PERIOD_US (50 * 1000)
#define ADC_SAMPLES 16
#define ADC_MIN_CHANGE_MV 20

#define PWM_SPEED LEDC_LOW_SPEED_MODE
#define PWM_SLOTS 4 // un timer por pin, asi cada uno tiene su frecuencia
#define PWM_CLOCK_HZ 80000000
#define PWM_MAX_HZ 40000

typedef enum { M_OFF, M_INPUT, M_PULLUP, M_PULLDOWN, M_OUTPUT, M_ADC, M_PWM, M_COUNT } pin_mode_id_t;

static const char *MODE_NAMES[M_COUNT] = {"off",    "input", "input_pullup", "input_pulldown",
                                          "output", "adc",   "pwm"};

static pin_mode_id_t modes[GPIO_NUM_MAX];
static int levels[GPIO_NUM_MAX]; // 0/1 en digital, lectura cruda en ADC
static int millivolts[GPIO_NUM_MAX];

static struct {
    bool used;
    int pin;
    int freq;
    double duty; // porcentaje
} pwm[PWM_SLOTS];

static SemaphoreHandle_t send_lock;
static bool observing;

static adc_oneshot_unit_handle_t adc_units[2];
static adc_cali_handle_t adc_calis[2];

// Excluye 1 y 3 (USB), 6-11 (flash) y los numeros que no existen.
bool pinmon_pin_allowed(int pin)
{
    if (pin < 0 || pin > 39) return false;
    if (pin == 1 || pin == 3 || (pin >= 6 && pin <= 11)) return false;
    if (pin == 20 || pin == 24 || (pin >= 28 && pin <= 31) || pin == 37 || pin == 38) return false;
    return true;
}

bool pinmon_has_room(size_t bytes)
{
    size_t room = 0;
    return send_lock != NULL && uart_get_tx_buffer_free_size(PORT, &room) == ESP_OK && room >= bytes;
}

void pinmon_send_line(const char *line)
{
    if (send_lock == NULL) return;
    // El candado evita que dos tareas mezclen sus lineas.
    xSemaphoreTake(send_lock, portMAX_DELAY);
    uart_write_bytes(PORT, line, strlen(line));
    uart_write_bytes(PORT, "\n", 1);
    xSemaphoreGive(send_lock);
}

static void send_hello(void)
{
    char out[80];
    snprintf(out, sizeof(out), "{\"evt\":\"hello\",\"fw\":\"pinmon\",\"ver\":4,\"mode\":\"%s\"}",
             observing ? "observer" : "test");
    pinmon_send_line(out);
}

static void send_error(const char *msg)
{
    char out[96];
    snprintf(out, sizeof(out), "{\"evt\":\"error\",\"msg\":\"%s\"}", msg);
    pinmon_send_line(out);
}

static int pwm_slot(int pin)
{
    for (int i = 0; i < PWM_SLOTS; i++) {
        if (pwm[i].used && pwm[i].pin == pin) return i;
    }
    return -1;
}

static void send_pin(int pin)
{
    char extra[48] = "";
    if (modes[pin] == M_ADC) {
        snprintf(extra, sizeof(extra), ",\"mv\":%d", millivolts[pin]);
    } else if (modes[pin] == M_PWM) {
        int slot = pwm_slot(pin);
        snprintf(extra, sizeof(extra), ",\"freq\":%d,\"duty\":%.1f", pwm[slot].freq, pwm[slot].duty);
    }

    char out[160];
    snprintf(out, sizeof(out), "{\"evt\":\"pin\",\"pin\":%d,\"mode\":\"%s\",\"value\":%d%s,\"t\":%lld}",
             pin, MODE_NAMES[modes[pin]], levels[pin], extra,
             (long long)(esp_timer_get_time() / 1000));
    pinmon_send_line(out);
}

// Promedia varias muestras. Devuelve false si la lectura falla.
static bool read_adc(int pin, int *raw, int *mv)
{
    adc_unit_t unit;
    adc_channel_t channel;
    if (adc_oneshot_io_to_channel(pin, &unit, &channel) != ESP_OK) return false;

    int sum = 0;
    for (int i = 0; i < ADC_SAMPLES; i++) {
        int sample;
        if (adc_oneshot_read(adc_units[unit], channel, &sample) != ESP_OK) return false;
        sum += sample;
    }
    *raw = sum / ADC_SAMPLES;
    if (adc_calis[unit] == NULL || adc_cali_raw_to_voltage(adc_calis[unit], *raw, mv) != ESP_OK) {
        *mv = *raw * 3300 / 4095; // aproximacion sin calibrar
    }
    return true;
}

static bool setup_adc(int pin)
{
    adc_unit_t unit;
    adc_channel_t channel;
    if (adc_oneshot_io_to_channel(pin, &unit, &channel) != ESP_OK) return false;

    adc_oneshot_chan_cfg_t cfg = {.atten = ADC_ATTEN_DB_12, .bitwidth = ADC_BITWIDTH_DEFAULT};
    return adc_oneshot_config_channel(adc_units[unit], channel, &cfg) == ESP_OK;
}

// attach conecta el canal al pin; despues basta con cambiar el ciclo de trabajo.
static bool apply_pwm(int slot, int freq, double duty, bool attach)
{
    uint32_t bits = ledc_find_suitable_duty_resolution(PWM_CLOCK_HZ, freq);
    if (bits == 0) return false;

    ledc_timer_config_t timer = {
        .speed_mode = PWM_SPEED,
        .duty_resolution = (ledc_timer_bit_t)bits,
        .timer_num = (ledc_timer_t)slot,
        .freq_hz = freq,
        .clk_cfg = LEDC_USE_APB_CLK,
    };
    if (ledc_timer_config(&timer) != ESP_OK) return false;

    uint32_t full = 1u << bits;
    uint32_t counts = (uint32_t)(duty / 100.0 * full + 0.5);
    // Con la resolucion maxima el 100 % exacto desborda el contador.
    if (bits >= SOC_LEDC_TIMER_BIT_WIDTH && counts >= full) counts = full - 1;

    if (attach) {
        ledc_channel_config_t channel = {
            .gpio_num = pwm[slot].pin,
            .speed_mode = PWM_SPEED,
            .channel = (ledc_channel_t)slot,
            .timer_sel = (ledc_timer_t)slot,
            .duty = counts,
        };
        if (ledc_channel_config(&channel) != ESP_OK) return false;
    } else if (ledc_set_duty(PWM_SPEED, (ledc_channel_t)slot, counts) != ESP_OK ||
               ledc_update_duty(PWM_SPEED, (ledc_channel_t)slot) != ESP_OK) {
        return false;
    }

    pwm[slot].freq = freq;
    pwm[slot].duty = duty;
    return true;
}

static void release_pin(int pin)
{
    if (modes[pin] == M_PWM) {
        int slot = pwm_slot(pin);
        ledc_stop(PWM_SPEED, (ledc_channel_t)slot, 0);
        pwm[slot].used = false;
    }
    gpio_reset_pin(pin);
    modes[pin] = M_OFF;
    levels[pin] = 0;
}

static void set_mode(int pin, pin_mode_id_t mode)
{
    if (pin >= 34 && mode != M_OFF && mode != M_INPUT && mode != M_ADC) {
        send_error("GPIO 34-39: solo entrada, sin pull interno");
        return;
    }
    adc_unit_t unit;
    adc_channel_t channel;
    if (mode == M_ADC && adc_oneshot_io_to_channel(pin, &unit, &channel) != ESP_OK) {
        send_error("este pin no tiene ADC");
        return;
    }
    int free_slot = -1;
    for (int i = 0; i < PWM_SLOTS && free_slot < 0; i++) {
        if (!pwm[i].used || pwm[i].pin == pin) free_slot = i;
    }
    if (mode == M_PWM && free_slot < 0) {
        send_error("maximo 4 pines PWM a la vez");
        return;
    }

    release_pin(pin);

    bool ok = true;
    if (mode == M_ADC) {
        ok = setup_adc(pin) && read_adc(pin, &levels[pin], &millivolts[pin]);
    } else if (mode == M_PWM) {
        pwm[free_slot].used = true;
        pwm[free_slot].pin = pin;
        ok = apply_pwm(free_slot, 1000, 0, true);
        if (!ok) pwm[free_slot].used = false;
    } else {
        gpio_config_t cfg = {
            .pin_bit_mask = 1ULL << pin,
            // INPUT_OUTPUT permite releer el nivel real de una salida.
            .mode = mode == M_OUTPUT ? GPIO_MODE_INPUT_OUTPUT
                    : mode == M_OFF  ? GPIO_MODE_DISABLE
                                     : GPIO_MODE_INPUT,
            .pull_up_en = mode == M_PULLUP ? GPIO_PULLUP_ENABLE : GPIO_PULLUP_DISABLE,
            .pull_down_en = mode == M_PULLDOWN ? GPIO_PULLDOWN_ENABLE : GPIO_PULLDOWN_DISABLE,
            .intr_type = GPIO_INTR_DISABLE,
        };
        ok = gpio_config(&cfg) == ESP_OK;
        if (ok && mode == M_OUTPUT) gpio_set_level(pin, 0);
        if (ok && mode != M_OFF) levels[pin] = gpio_get_level(pin);
    }

    if (ok) {
        modes[pin] = mode;
    } else {
        send_error("no se pudo configurar el pin");
    }
    send_pin(pin);
}

static void handle_command(const cJSON *root)
{
    const char *cmd = cJSON_GetStringValue(cJSON_GetObjectItem(root, "cmd"));
    if (cmd == NULL) {
        send_error("falta cmd");
        return;
    }
    if (strcmp(cmd, "hello") == 0) {
        send_hello();
        return;
    }
    if (strcmp(cmd, "state") == 0) {
        if (observing) {
            pinmon_observer_state();
            return;
        }
        for (int p = 0; p < GPIO_NUM_MAX; p++) {
            if (modes[p] != M_OFF) send_pin(p);
        }
        return;
    }

    const cJSON *pin_item = cJSON_GetObjectItem(root, "pin");
    if (!cJSON_IsNumber(pin_item) || !pinmon_pin_allowed(pin_item->valueint)) {
        send_error("pin no permitido");
        return;
    }
    int pin = pin_item->valueint;

    // Observando, la app no puede cambiar nada de tu programa.
    if (observing) {
        if (strcmp(cmd, "capture") == 0 && pinmon_observer_watched(pin)) {
            pinmon_capture(pin);
        } else {
            send_error("modo observador: solo se puede mirar");
        }
        return;
    }

    if (strcmp(cmd, "mode") == 0) {
        const char *name = cJSON_GetStringValue(cJSON_GetObjectItem(root, "mode"));
        for (int m = 0; name != NULL && m < M_COUNT; m++) {
            if (strcmp(name, MODE_NAMES[m]) == 0) {
                set_mode(pin, (pin_mode_id_t)m);
                return;
            }
        }
        send_error("modo desconocido");
    } else if (strcmp(cmd, "write") == 0) {
        const cJSON *value = cJSON_GetObjectItem(root, "value");
        if (modes[pin] != M_OUTPUT || !cJSON_IsNumber(value)) {
            send_error("el pin debe estar en modo output");
            return;
        }
        gpio_set_level(pin, value->valueint != 0);
        levels[pin] = gpio_get_level(pin);
        send_pin(pin);
    } else if (strcmp(cmd, "capture") == 0) {
        // En ADC o apagado la captura cambiaria la configuracion del pin.
        if (modes[pin] == M_OFF || modes[pin] == M_ADC) {
            send_error("pon el pin en entrada, salida o pwm para capturar");
            return;
        }
        pinmon_capture(pin);
    } else if (strcmp(cmd, "pwm") == 0) {
        const cJSON *freq = cJSON_GetObjectItem(root, "freq");
        const cJSON *duty = cJSON_GetObjectItem(root, "duty");
        if (modes[pin] != M_PWM || !cJSON_IsNumber(freq) || !cJSON_IsNumber(duty)) {
            send_error("el pin debe estar en modo pwm");
            return;
        }
        if (freq->valueint < 1 || freq->valueint > PWM_MAX_HZ || duty->valuedouble < 0 ||
            duty->valuedouble > 100) {
            send_error("pwm fuera de rango: 1-40000 Hz, 0-100 %");
            return;
        }
        if (!apply_pwm(pwm_slot(pin), freq->valueint, duty->valuedouble, false)) {
            send_error("no se pudo aplicar el pwm");
        }
        send_pin(pin);
    } else {
        send_error("comando desconocido");
    }
}

static void poll_pins(void)
{
    static int64_t last_adc;
    bool adc_due = esp_timer_get_time() - last_adc >= ADC_PERIOD_US;
    if (adc_due) last_adc = esp_timer_get_time();

    for (int p = 0; p < GPIO_NUM_MAX; p++) {
        if (modes[p] == M_ADC) {
            int raw, mv;
            if (adc_due && read_adc(p, &raw, &mv) && abs(mv - millivolts[p]) >= ADC_MIN_CHANGE_MV) {
                levels[p] = raw;
                millivolts[p] = mv;
                send_pin(p);
            }
        } else if (modes[p] != M_OFF && modes[p] != M_PWM) {
            // Pulsos menores a ~10 ms pueden perderse.
            int level = gpio_get_level(p);
            if (level != levels[p]) {
                levels[p] = level;
                send_pin(p);
            }
        }
    }
}

static void monitor_task(void *arg)
{
    static char line[LINE_MAX_LEN];
    size_t len = 0;
    bool overflow = false;

    send_hello();
    for (;;) {
        uint8_t byte;
        // Espera hasta 10 ms por datos y luego vacia lo que haya llegado.
        TickType_t wait = pdMS_TO_TICKS(10);
        while (uart_read_bytes(PORT, &byte, 1, wait) == 1) {
            wait = 0;
            if (byte == '\n') {
                if (!overflow && len > 0) {
                    line[len] = '\0';
                    cJSON *root = cJSON_Parse(line);
                    if (root) {
                        handle_command(root);
                        cJSON_Delete(root);
                    } else {
                        send_error("JSON invalido");
                    }
                }
                len = 0;
                overflow = false;
            } else if (len < LINE_MAX_LEN - 1) {
                line[len++] = (char)byte;
            } else {
                overflow = true;
            }
        }

        if (observing) {
            pinmon_observer_poll();
        } else {
            poll_pins();
        }
    }
}

static esp_err_t init_adc(void)
{
    for (int u = 0; u < 2; u++) {
        adc_oneshot_unit_init_cfg_t cfg = {.unit_id = u == 0 ? ADC_UNIT_1 : ADC_UNIT_2};
        esp_err_t err = adc_oneshot_new_unit(&cfg, &adc_units[u]);
        if (err != ESP_OK) return err;

        // Si el chip no admite calibracion queda en NULL y se usa la aproximacion.
        adc_cali_line_fitting_config_t cali = {
            .unit_id = cfg.unit_id,
            .atten = ADC_ATTEN_DB_12,
            .bitwidth = ADC_BITWIDTH_DEFAULT,
            .default_vref = 1100,
        };
        if (adc_cali_create_scheme_line_fitting(&cali, &adc_calis[u]) != ESP_OK) adc_calis[u] = NULL;
    }
    return ESP_OK;
}

static esp_err_t start_common(void)
{
    if (send_lock != NULL) return ESP_ERR_INVALID_STATE;
    // Tu programa puede haber instalado ya el driver de la consola.
    if (!uart_is_driver_installed(PORT)) {
        esp_err_t err = uart_driver_install(PORT, 1024, 4096, 0, NULL, 0);
        if (err != ESP_OK) return err;
    }
    send_lock = xSemaphoreCreateMutex();
    return send_lock != NULL ? ESP_OK : ESP_ERR_NO_MEM;
}

static esp_err_t start_task(void)
{
    return xTaskCreate(monitor_task, "pinmon", 4096, NULL, 5, NULL) == pdPASS ? ESP_OK : ESP_ERR_NO_MEM;
}

esp_err_t pinmon_start(void)
{
    esp_err_t err = start_common();
    if (err != ESP_OK) return err;
    // Los avisos informativos de GPIO llenarian la consola y la base de datos.
    esp_log_level_set("gpio", ESP_LOG_WARN);
    err = init_adc();
    return err != ESP_OK ? err : start_task();
}

esp_err_t pinmon_start_observer(void)
{
    // No se inicia el ADC: queda libre para tu programa.
    esp_err_t err = start_common();
    if (err != ESP_OK) return err;
    observing = true;
    // printf pasa por el mismo driver y no corta los mensajes a medias.
    uart_vfs_dev_use_driver(PORT);
    return start_task();
}
