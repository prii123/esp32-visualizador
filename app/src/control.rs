//! Pestana "Control": mandos que declara tu programa y datos que informa.

use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, RichText};
use serde_json::{json, Value};

/// Cada cuanto se avisa a la placa de que la app sigue ahi (ella espera 500 ms).
pub const ALIVE_PERIOD: Duration = Duration::from_millis(100);

pub struct Knob {
    pub name: String,
    pub min: i32,
    pub max: i32,
    /// Lo que la placa dice estar usando.
    pub value: i32,
    /// Posicion del mando en la app.
    wanted: i32,
}

#[derive(Default)]
pub struct Control {
    pub knobs: Vec<Knob>,
    pub readings: Vec<(String, f32)>,
    /// La placa confirma que obedece a la app.
    remote: bool,
    last_alive: Option<Instant>,
}

impl Control {
    pub fn knob(&mut self, name: String, min: i32, max: i32, value: i32) {
        match self.knobs.iter_mut().find(|k| k.name == name) {
            // La posicion del mando es del usuario: una respuesta atrasada no la mueve.
            Some(k) => (k.min, k.max, k.value) = (min, max, value),
            None => self.knobs.push(Knob { name, min, max, value, wanted: value }),
        }
    }

    pub fn reading(&mut self, name: String, value: f32) {
        match self.readings.iter_mut().find(|r| r.0 == name) {
            Some(r) => r.1 = value,
            None => self.readings.push((name, value)),
        }
    }

    pub fn set_remote(&mut self, on: bool) {
        // Al ganar o perder el control la placa vuelve a la posicion segura; los mandos tambien.
        if on != self.remote {
            for k in &mut self.knobs {
                k.wanted = k.min;
            }
        }
        self.remote = on;
        self.last_alive = None;
    }

    pub fn is_remote(&self) -> bool {
        self.remote
    }

    /// Senal de vida mientras la app tiene el control.
    pub fn alive(&mut self) -> Option<Value> {
        if !self.remote || self.last_alive.is_some_and(|t| t.elapsed() < ALIVE_PERIOD) {
            return None;
        }
        self.last_alive = Some(Instant::now());
        Some(json!({"cmd": "alive"}))
    }

    /// Pone todos los mandos en su posicion segura y devuelve la orden.
    pub fn stop(&mut self) -> Value {
        for k in &mut self.knobs {
            k.wanted = k.min;
        }
        json!({"cmd": "stop"})
    }

    /// Devuelve las ordenes a enviar.
    pub fn ui(&mut self, ui: &mut egui::Ui, ready: bool, step: Option<&str>) -> Vec<Value> {
        let mut commands = Vec::new();
        if self.knobs.is_empty() && self.readings.is_empty() {
            ui.label("Tu programa no ha declarado mandos. Usa pinmon_control(\"nombre\", min, max)");
            ui.label("y conecta la placa (libreria de ESP8266).");
            return commands;
        }

        if !self.knobs.is_empty() {
            let mut wanted = self.remote;
            let toggle = egui::Checkbox::new(&mut wanted, RichText::new("Control desde la PC").size(18.0));
            if ui.add_enabled(ready, toggle).changed() {
                commands.push(json!({"cmd": "remote", "on": wanted}));
            }
            if self.remote {
                ui.colored_label(Color32::YELLOW, "La PC tiene el control. Espacio o Esc: PARAR.");
                let stop = egui::Button::new(RichText::new("PARAR").size(28.0).color(Color32::WHITE))
                    .fill(Color32::from_rgb(190, 40, 40))
                    .min_size(egui::vec2(240.0, 56.0));
                if ui.add(stop).clicked() {
                    commands.push(self.stop());
                }
            } else {
                ui.label("Apagado: tu programa obedece a su fuente habitual.");
            }
            // Lo que dice estar haciendo tu programa (pinmon_step).
            if let Some(step) = step {
                ui.label(RichText::new(format!("Tu programa: {step}")).size(18.0).strong());
            }
            ui.add_space(8.0);

            let enabled = ready && self.remote;
            for k in &mut self.knobs {
                ui.add_enabled_ui(enabled, |ui| {
                    ui.label(format!("{}  (de {} a {})", k.name, k.min, k.max));
                    // Un mando de dos posiciones se muestra como dos botones.
                    let changed = if k.max - k.min == 1 {
                        let before = k.wanted;
                        let (off, on) = if k.name == "giro" { ("Normal", "Invertido") } else { ("Apagado", "Encendido") };
                        ui.horizontal(|ui| {
                            for (value, text) in [(k.min, off), (k.max, on)] {
                                let button = egui::Button::new(RichText::new(text).size(18.0))
                                    .selected(k.wanted == value)
                                    .min_size(egui::vec2(130.0, 36.0));
                                if ui.add(button).clicked() {
                                    k.wanted = value;
                                }
                            }
                        });
                        k.wanted != before
                    } else {
                        ui.spacing_mut().slider_width = 320.0;
                        ui.add(egui::Slider::new(&mut k.wanted, k.min..=k.max)).changed()
                    };
                    if changed {
                        commands.push(json!({"cmd": "set", "name": k.name, "value": k.wanted}));
                    }
                    ui.label(format!("La placa usa: {}", k.value));
                });
                ui.add_space(6.0);
            }
        }

        if !self.readings.is_empty() {
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                for (name, value) in &self.readings {
                    ui.group(|ui| {
                        ui.vertical(|ui| {
                            ui.label(name);
                            ui.label(RichText::new(format!("{value:.1}")).size(28.0));
                        });
                    });
                }
            });
        }
        commands
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn solo_avisa_que_sigue_viva_con_el_control_activo() {
        let mut c = Control::default();
        assert!(c.alive().is_none());
        c.set_remote(true);
        assert_eq!(c.alive().unwrap()["cmd"], "alive");
        // Enseguida no repite.
        assert!(c.alive().is_none());
        c.set_remote(false);
        assert!(c.alive().is_none());
    }

    #[test]
    fn parar_y_perder_el_control_devuelven_los_mandos_a_su_minimo() {
        let mut c = Control::default();
        c.knob("acelerador".into(), 0, 30, 0);
        c.knobs[0].wanted = 20;
        c.knob("acelerador".into(), 0, 30, 20);
        assert_eq!(c.knobs[0].wanted, 20);
        assert_eq!(c.stop()["cmd"], "stop");
        assert_eq!(c.knobs[0].wanted, 0);
        c.set_remote(true);
        c.knobs[0].wanted = 15;
        // Una respuesta atrasada con 0 no mueve el mando.
        c.knob("acelerador".into(), 0, 30, 0);
        assert_eq!(c.knobs[0].wanted, 15);
        c.set_remote(false);
        assert_eq!(c.knobs[0].wanted, 0);
    }
}
