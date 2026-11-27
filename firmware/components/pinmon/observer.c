// Modo observador: informa de lo que hace tu programa sin cambiar su configuracion.
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "driver/gpio.h"
#include "driver/ledc.h"
#include "esp_system.h"
#include "esp_timer.h"
#include "freertos/FreeRTOS.h"
#include "freertos/task.h"
#include "pinmon.h"
#include "pinmon_internal.h"
#include "soc/gpio_reg.h"
#include "soc/gpio_sig_map.h"
#include "soc/gpio_struct.h"
#include "soc/ledc_struct.h"

#define NAME_LEN 24
#define MAX_TASKS 24
#define PWM_PERIOD_US (100 * 1000)
#define SYS_PERIOD_US (1000 * 1000)

typedef struct {
    bool watched;
    bool analog; // el programa informa el voltaje; el pin no se lee
    char name[NAME_LEN];
    // Ultimo estado enviado.
    const char *mode;
    int value;
    int freq;
    int duty_tenths;
    int mv;
    int64_t mv_sent_us;
} watch_t;

static watch_t watches[GPIO_NUM_MAX];

// ESP-NOW: los callbacks solo anotan; la tarea del monitor envia el resumen.
static struct {
    uint32_t tx, fail, rx;
    uint8_t tx_peer[6], rx_peer[6];
    int rx_len;
    bool dirty;
} espnow;
static portMUX_TYPE espnow_lock = portMUX_INITIALIZER_UNLOCKED;

// Quita lo que romperia el JSON.
static void clean(char *out, size_t size, const char *text)
{
    size_t i = 0;
    for (; text && *text && i + 1 < size; text++) {
        char c = *text;
        out[i++] = (c == '"' || c == '\\' || (unsigned char)c < 32) ? '\'' : c;
    }
    out[i] = '\0';
}

static long long now_ms(void)
{
    return (long long)(esp_timer_get_time() / 1000);
}

static void send_watch(int pin)
{
    char out[96];
    snprintf(out, sizeof(out), "{\"evt\":\"watch\",\"pin\":%d,\"name\":\"%s\"}", pin, watches[pin].name);
    pinmon_send_line(out);
}

static void send_state(int pin)
{
    watch_t *w = &watches[pin];
    if (w->mode == NULL) return;

    char extra[48] = "";
    if (w->analog) {
        snprintf(extra, sizeof(extra), ",\"mv\":%d", w->mv);
    } else if (strcmp(w->mode, "pwm") == 0) {
        snprintf(extra, sizeof(extra), ",\"freq\":%d,\"duty\":%d.%d", w->freq, w->duty_tenths / 10,
                 w->duty_tenths % 10);
    }
    char out[160];
    snprintf(out, sizeof(out), "{\"evt\":\"pin\",\"pin\":%d,\"mode\":\"%s\",\"value\":%d%s,\"t\":%lld}",
             pin, w->mode, w->value, extra, now_ms());
    pinmon_send_line(out);
}

static bool output_enabled(int pin)
{
    uint32_t bits = pin < 32 ? REG_READ(GPIO_ENABLE_REG) >> pin : REG_READ(GPIO_ENABLE1_REG) >> (pin - 32);
    return bits & 1;
}

// Si el pin lo maneja el LEDC, devuelve su frecuencia y ciclo.
static bool read_pwm(int pin, int *freq, int *duty_tenths)
{
    int signal = GPIO.func_out_sel_cfg[pin].func_sel;
    if (signal < LEDC_HS_SIG_OUT0_IDX || signal >= LEDC_LS_SIG_OUT0_IDX + 8) return false;

    ledc_mode_t speed = signal < LEDC_LS_SIG_OUT0_IDX ? LEDC_HIGH_SPEED_MODE : LEDC_LOW_SPEED_MODE;
    int channel = (signal - LEDC_HS_SIG_OUT0_IDX) % 8;
    int timer = LEDC.channel_group[speed].channel[channel].conf0.timer_sel;
    uint32_t bits = LEDC.timer_group[speed].timer[timer].conf.duty_resolution;
    if (bits == 0) return false;

    *freq = (int)ledc_get_freq(speed, (ledc_timer_t)timer);
    uint64_t duty = ledc_get_duty(speed, (ledc_channel_t)channel);
    *duty_tenths = (int)((duty * 1000 + (1ULL << (bits - 1))) >> bits);
    return true;
}

static void poll_pin(int pin, bool pwm_due)
{
    watch_t *w = &watches[pin];
    int freq = 0, duty = 0;
    if (output_enabled(pin) && read_pwm(pin, &freq, &duty)) {
        bool changed = w->mode == NULL || strcmp(w->mode, "pwm") != 0 || freq != w->freq ||
                       abs(duty - w->duty_tenths) >= 5;
        if (pwm_due && changed) {
            w->mode = "pwm";
            w->value = 0;
            w->freq = freq;
            w->duty_tenths = duty;
            send_state(pin);
        }
        return;
    }

    // Solo activa la lectura; no toca direccion, pulls ni salida. Se repite por si
    // el programa reconfigura el pin.
    gpio_input_enable(pin);
    const char *mode = output_enabled(pin) ? "output" : "input";
    int level = gpio_get_level(pin);
    if (w->mode == NULL || strcmp(w->mode, mode) != 0 || level != w->value) {
        w->mode = mode;
        w->value = level;
        send_state(pin);
    }
}

static const char *reset_reason(void)
{
    switch (esp_reset_reason()) {
    case ESP_RST_POWERON: return "encendido";
    case ESP_RST_SW: return "reinicio por software";
    case ESP_RST_PANIC: return "error grave (panic)";
    case ESP_RST_INT_WDT:
    case ESP_RST_TASK_WDT:
    case ESP_RST_WDT: return "watchdog";
    case ESP_RST_BROWNOUT: return "caida de voltaje";
    case ESP_RST_DEEPSLEEP: return "despertar de deep sleep";
    default: return "otro";
    }
}

static void send_system(void)
{
    static char out[2560];
    int len = snprintf(out, sizeof(out),
                       "{\"evt\":\"sys\",\"uptime\":%lld,\"heap\":%lu,\"min_heap\":%lu,\"reset\":\"%s\",\"tasks\":[",
                       now_ms(), (unsigned long)esp_get_free_heap_size(),
                       (unsigned long)esp_get_minimum_free_heap_size(), reset_reason());
#if configUSE_TRACE_FACILITY
    static TaskStatus_t tasks[MAX_TASKS];
    // Devuelve 0 si hay mas tareas que sitio.
    UBaseType_t count = uxTaskGetSystemState(tasks, MAX_TASKS, NULL);
    for (UBaseType_t i = 0; i < count && len < (int)sizeof(out) - 128; i++) {
        char name[NAME_LEN];
        clean(name, sizeof(name), tasks[i].pcTaskName);
        int core = -1;
#if configTASKLIST_INCLUDE_COREID
        if (tasks[i].xCoreID != tskNO_AFFINITY) core = tasks[i].xCoreID;
#endif
        len += snprintf(out + len, sizeof(out) - len,
                        "%s{\"name\":\"%s\",\"state\":%d,\"stack\":%lu,\"prio\":%u,\"core\":%d}",
                        i ? "," : "", name, (int)tasks[i].eCurrentState,
                        (unsigned long)tasks[i].usStackHighWaterMark,
                        (unsigned)tasks[i].uxCurrentPriority, core);
    }
#endif
    snprintf(out + len, sizeof(out) - len, "]}");
    pinmon_send_line(out);
}

static void format_mac(char out[18], const uint8_t *mac)
{
    snprintf(out, 18, "%02X:%02X:%02X:%02X:%02X:%02X", mac[0], mac[1], mac[2], mac[3], mac[4], mac[5]);
}

static void send_espnow(void)
{
    portENTER_CRITICAL(&espnow_lock);
    __typeof__(espnow) copy = espnow;
    espnow.dirty = false;
    portEXIT_CRITICAL(&espnow_lock);

    char tx_peer[18], rx_peer[18], out[192];
    format_mac(tx_peer, copy.tx_peer);
    format_mac(rx_peer, copy.rx_peer);
    snprintf(out, sizeof(out),
             "{\"evt\":\"espnow\",\"tx\":%lu,\"fail\":%lu,\"rx\":%lu,\"tx_peer\":\"%s\",\"rx_peer\":\"%s\",\"rx_len\":%d}",
             (unsigned long)copy.tx, (unsigned long)copy.fail, (unsigned long)copy.rx, tx_peer, rx_peer,
             copy.rx_len);
    pinmon_send_line(out);
}

void pinmon_espnow_sent(const uint8_t *mac, bool ok)
{
    portENTER_CRITICAL(&espnow_lock);
    espnow.tx++;
    if (!ok) espnow.fail++;
    if (mac) memcpy(espnow.tx_peer, mac, 6);
    espnow.dirty = true;
    portEXIT_CRITICAL(&espnow_lock);
}

void pinmon_espnow_received(const uint8_t *mac, int len)
{
    portENTER_CRITICAL(&espnow_lock);
    espnow.rx++;
    espnow.rx_len = len;
    if (mac) memcpy(espnow.rx_peer, mac, 6);
    espnow.dirty = true;
    portEXIT_CRITICAL(&espnow_lock);
}

void pinmon_observer_poll(void)
{
    static int64_t last_pwm, last_sys, last_espnow;
    int64_t now = esp_timer_get_time();
    bool pwm_due = now - last_pwm >= PWM_PERIOD_US;
    if (pwm_due) last_pwm = now;

    for (int p = 0; p < GPIO_NUM_MAX; p++) {
        if (watches[p].watched && !watches[p].analog) poll_pin(p, pwm_due);
    }
    // Como mucho diez resumenes por segundo, aunque lleguen miles de mensajes.
    if (espnow.dirty && now - last_espnow >= 100 * 1000) {
        last_espnow = now;
        send_espnow();
    }
    if (now - last_sys >= SYS_PERIOD_US) {
        last_sys = now;
        send_system();
    }
}

void pinmon_observer_state(void)
{
    if (espnow.tx || espnow.rx) send_espnow();
    for (int p = 0; p < GPIO_NUM_MAX; p++) {
        if (!watches[p].watched) continue;
        send_watch(p);
        send_state(p);
    }
}

bool pinmon_observer_watched(int pin)
{
    return watches[pin].watched && !watches[pin].analog;
}

void pinmon_watch(int pin, const char *name)
{
    if (!pinmon_pin_allowed(pin)) return;
    clean(watches[pin].name, NAME_LEN, name);
    watches[pin].mode = NULL;
    watches[pin].watched = true;
    send_watch(pin);
}

void pinmon_report_mv(int pin, int mv)
{
    if (!pinmon_pin_allowed(pin) || !watches[pin].watched) return;

    watch_t *w = &watches[pin];
    int64_t now = esp_timer_get_time();
    bool first = !w->analog;
    if (!first && (abs(mv - w->mv) < 20 || now - w->mv_sent_us < 50 * 1000)) return;

    w->analog = true;
    w->mode = "adc";
    w->value = 0;
    w->mv = mv;
    w->mv_sent_us = now;
    send_state(pin);
}

void pinmon_step(const char *name)
{
    // Mejor perder un aviso que frenar tu programa esperando al puerto serie.
    if (!pinmon_has_room(128)) return;

    char safe[NAME_LEN], out[96];
    clean(safe, sizeof(safe), name);
    snprintf(out, sizeof(out), "{\"evt\":\"step\",\"name\":\"%s\",\"us\":%lld}", safe,
             (long long)esp_timer_get_time());
    pinmon_send_line(out);
}
