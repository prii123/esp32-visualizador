//! Pestana "Programa": por donde va tu codigo, tareas y memoria (modo observador).

use eframe::egui::{self, Color32, RichText};
use serde::Deserialize;

#[derive(Deserialize, Clone)]
pub struct Task {
    pub name: String,
    pub state: u8,
    /// Bytes de pila que nunca llegaron a usarse.
    pub stack: u32,
    pub prio: u32,
    /// -1: sin nucleo fijo o dato no disponible.
    pub core: i32,
}

pub struct System {
    pub uptime_ms: u64,
    pub heap: u32,
    pub min_heap: u32,
    pub reset: String,
    pub tasks: Vec<Task>,
}

#[derive(Debug, PartialEq)]
pub struct StepStats {
    pub name: String,
    pub count: u32,
    pub last_us: u64,
    pub total_us: u64,
    pub max_us: u64,
}

#[derive(Default)]
pub struct Program {
    /// En orden de aparicion.
    pub steps: Vec<StepStats>,
    /// Paso en curso y cuando empezo (reloj de la placa).
    pub current: Option<(String, u64)>,
    pub system: Option<System>,
}

impl Program {
    /// Un paso dura hasta que empieza el siguiente.
    pub fn step(&mut self, name: String, us: u64) {
        if let Some((previous, started)) = self.current.take() {
            if let Some(took) = us.checked_sub(started) {
                if let Some(s) = self.steps.iter_mut().find(|s| s.name == previous) {
                    s.count += 1;
                    s.last_us = took;
                    s.total_us += took;
                    s.max_us = s.max_us.max(took);
                }
            }
        }
        // Limite por si los nombres incluyen datos variables.
        if self.steps.len() < 100 && !self.steps.iter().any(|s| s.name == name) {
            self.steps.push(StepStats { name: name.clone(), count: 0, last_us: 0, total_us: 0, max_us: 0 });
        }
        self.current = Some((name, us));
    }

    pub fn ui(&self, ui: &mut egui::Ui) {
        match &self.current {
            Some((name, _)) => {
                ui.label("Ejecutando ahora:");
                ui.label(RichText::new(name).size(28.0).color(Color32::from_rgb(80, 200, 120)));
            }
            None => {
                ui.label("Sin pasos todavia: usa pinmon_step(\"nombre\") en tu programa.");
            }
        }
        if !self.steps.is_empty() {
            egui::Grid::new("pasos").striped(true).spacing([24.0, 4.0]).show(ui, |ui| {
                for title in ["Paso", "Veces", "Ultima", "Promedio", "Maxima"] {
                    ui.strong(title);
                }
                ui.end_row();
                let ms = |us: u64| format!("{:.1} ms", us as f64 / 1000.0);
                for s in &self.steps {
                    ui.label(&s.name);
                    ui.label(s.count.to_string());
                    ui.label(ms(s.last_us));
                    ui.label(ms(s.total_us / u64::from(s.count.max(1))));
                    ui.label(ms(s.max_us));
                    ui.end_row();
                }
            });
        }

        ui.separator();
        let Some(sys) = &self.system else {
            ui.label("La informacion del sistema solo llega en modo observador.");
            return;
        };
        ui.label(format!(
            "Encendida hace {:.0} s. Memoria libre: {} KB (minima: {} KB). Ultimo arranque: {}.",
            sys.uptime_ms as f64 / 1000.0,
            sys.heap / 1024,
            sys.min_heap / 1024,
            sys.reset
        ));
        if sys.tasks.is_empty() {
            ui.label(if crate::board::current() == crate::board::Board::Esp8266 {
                "El ESP8266 con Arduino no tiene lista de tareas."
            } else {
                "Sin lista de tareas: activa CONFIG_FREERTOS_USE_TRACE_FACILITY=y."
            });
            return;
        }
        egui::Grid::new("tareas").striped(true).spacing([24.0, 4.0]).show(ui, |ui| {
            for title in ["Tarea", "Estado", "Pila libre", "Prioridad", "Nucleo"] {
                ui.strong(title);
            }
            ui.end_row();
            let mut tasks = sys.tasks.clone();
            tasks.sort_by(|a, b| a.name.cmp(&b.name));
            for t in tasks {
                ui.label(&t.name);
                // Orden de eTaskState en FreeRTOS.
                ui.label(["ejecutando", "lista", "esperando", "suspendida", "borrada"]
                    .get(usize::from(t.state))
                    .copied()
                    .unwrap_or("?"));
                let color = if t.stack < 256 { Color32::YELLOW } else { ui.visuals().text_color() };
                ui.colored_label(color, format!("{} B", t.stack));
                ui.label(t.prio.to_string());
                ui.label(if t.core < 0 { "--".to_string() } else { t.core.to_string() });
                ui.end_row();
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mide_cuanto_dura_cada_paso() {
        let mut p = Program::default();
        p.step("a".into(), 0);
        p.step("b".into(), 300);
        p.step("a".into(), 400);
        p.step("b".into(), 900);
        assert_eq!(p.steps[0], StepStats { name: "a".into(), count: 2, last_us: 500, total_us: 800, max_us: 500 });
        assert_eq!(p.steps[1].count, 1);
        assert_eq!(p.current, Some(("b".into(), 900)));
    }
}
