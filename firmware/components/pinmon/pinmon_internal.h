#pragma once
#include <stdbool.h>
#include <stddef.h>

// Envia una linea completa; se puede llamar desde cualquier tarea.
void pinmon_send_line(const char *line);
// False si el monitor no arranco o no caben `bytes` sin esperar.
bool pinmon_has_room(size_t bytes);
bool pinmon_pin_allowed(int pin);
void pinmon_capture(int pin);

void pinmon_observer_poll(void);
void pinmon_observer_state(void);
bool pinmon_observer_watched(int pin);
