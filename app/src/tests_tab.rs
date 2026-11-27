//! Pestana "Pruebas": editar, guardar y ejecutar secuencias.

use std::collections::BTreeMap;
use std::time::Instant;

use eframe::egui::{self, Color32, RichText};
use serde_json::{json, Value};

use crate::board;
use crate::db::Db;
use crate::sequence::{Runner, Step};
use crate::PinState;

const PASS: Color32 = Color32::from_rgb(80, 200, 120);
const FAIL: Color32 = Color32::from_rgb(235, 100, 90);

const KINDS: [&str; 6] = ["Modo", "Escribir", "PWM", "Esperar", "Comprobar nivel", "Comprobar voltaje"];

fn kind_index(step: &Step) -> usize {
    match step {
        Step::Mode { .. } => 0,
        Step::Write { .. } => 1,
        Step::Pwm { .. } => 2,
        Step::Wait { .. } => 3,
        Step::ExpectLevel { .. } => 4,
        Step::ExpectVoltage { .. } => 5,
    }
}

fn new_step(kind: usize, pin: u8) -> Step {
    match kind {
        0 => Step::Mode { pin, mode: "output".into() },
        1 => Step::Write { pin, high: true },
        2 => Step::Pwm { pin, freq: 1000, duty: 50.0 },
        3 => Step::Wait { ms: 500 },
        4 => Step::ExpectLevel { pin, high: true },
        _ => Step::ExpectVoltage { pin, min: 0.0, max: board::current().vmax() },
    }
}

/// Prueba de un cable entre una salida y una entrada de la placa actual.
fn example() -> (String, Vec<Step>) {
    let (out, input, input_mode) = board::current().example();
    let steps = vec![
        Step::Mode { pin: input, mode: input_mode.into() },
        Step::Mode { pin: out, mode: "output".into() },
        Step::Write { pin: out, high: true },
        Step::Wait { ms: 500 },
        Step::ExpectLevel { pin: input, high: true },
        Step::Write { pin: out, high: false },
        Step::Wait { ms: 500 },
        Step::ExpectLevel { pin: input, high: false },
    ];
    (format!("Cable {} - {}", board::label(out), board::label(input)), steps)
}

fn pin_picker(ui: &mut egui::Ui, pin: &mut u8) {
    egui::ComboBox::from_id_salt("pin")
        .selected_text(board::label(*pin))
        .width(90.0)
        .show_ui(ui, |ui| {
            for p in board::current().usable_pins() {
                ui.selectable_value(pin, p, board::label(p));
            }
        });
}

fn level_picker(ui: &mut egui::Ui, high: &mut bool) {
    ui.selectable_value(high, true, "HIGH");
    ui.selectable_value(high, false, "LOW");
}

fn step_fields(ui: &mut egui::Ui, step: &mut Step) {
    match step {
        Step::Mode { pin, mode } => {
            pin_picker(ui, pin);
            egui::ComboBox::from_id_salt("modo")
                .selected_text(mode.clone())
                .show_ui(ui, |ui| {
                    for (value, label) in crate::MODES {
                        ui.selectable_value(mode, value.to_string(), label);
                    }
                });
        }
        Step::Write { pin, high } | Step::ExpectLevel { pin, high } => {
            pin_picker(ui, pin);
            level_picker(ui, high);
        }
        Step::Pwm { pin, freq, duty } => {
            pin_picker(ui, pin);
            ui.add(egui::DragValue::new(freq).range(1..=board::current().pwm_max_hz()).suffix(" Hz"));
            ui.add(egui::DragValue::new(duty).range(0.0..=100.0).speed(0.5).suffix(" %"));
        }
        Step::Wait { ms } => {
            ui.add(egui::DragValue::new(ms).range(1..=60_000).speed(10.0).suffix(" ms"));
        }
        Step::ExpectVoltage { pin, min, max } => {
            pin_picker(ui, pin);
            ui.label("entre");
            ui.add(egui::DragValue::new(min).range(0.0..=board::current().vmax()).speed(0.01).suffix(" V"));
            ui.label("y");
            ui.add(egui::DragValue::new(max).range(0.0..=board::current().vmax()).speed(0.01).suffix(" V"));
        }
    }
}

pub struct TestsTab {
    /// Id de la secuencia guardada que se esta editando.
    id: Option<i64>,
    name: String,
    steps: Vec<Step>,
    saved: Vec<(i64, String)>,
    runner: Option<Runner>,
    turn_off: bool,
    confirm_delete: bool,
    /// Ya se anoto el resultado de la ejecucion actual.
    recorded: bool,
    status: String,
}

impl TestsTab {
    pub fn new(db: &Db) -> Self {
        let (name, steps) = example();
        Self {
            id: None,
            name,
            steps,
            saved: db.sequences().unwrap_or_default(),
            runner: None,
            turn_off: true,
            confirm_delete: false,
            recorded: true,
            status: String::new(),
        }
    }

    pub fn is_running(&self) -> bool {
        self.runner.as_ref().is_some_and(|r| r.finished().is_none())
    }

    pub fn on_pin(&mut self, pin: u8, pins: &BTreeMap<u8, PinState>) {
        if let Some(runner) = &mut self.runner {
            runner.on_pin(pin, pins);
        }
    }

    pub fn on_error(&mut self, message: &str) {
        if let Some(runner) = &mut self.runner {
            runner.on_error(message);
        }
    }

    pub fn stop(&mut self, reason: &str) {
        if let Some(runner) = &mut self.runner {
            runner.stop(reason);
        }
    }

    /// Avanza la ejecucion (aunque se este viendo otra pestana). Devuelve comandos a enviar.
    pub fn tick(&mut self, db: &Db, pins: &BTreeMap<u8, PinState>) -> Vec<Value> {
        let Some(runner) = &mut self.runner else { return Vec::new() };
        let mut commands: Vec<Value> = runner.tick(Instant::now(), pins).into_iter().collect();
        if let (Some(passed), false) = (runner.finished(), self.recorded) {
            self.recorded = true;
            let detail: Vec<&str> = runner.results.iter().map(|r| r.detail.as_str()).collect();
            if let Err(e) = db.record_run(self.id, &self.name, passed, &detail.join(" | ")) {
                self.status = format!("Error de SQLite: {e}");
            }
            if self.turn_off {
                let off = runner.used_pins().into_iter().map(|p| json!({"cmd": "mode", "pin": p, "mode": "off"}));
                commands.extend(off);
            }
        }
        commands
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, db: &Db, ready: bool) {
        let running = self.is_running();
        ui.add_enabled_ui(!running, |ui| {
            self.file_bar(ui, db);
            self.editor(ui);
        });
        ui.separator();
        ui.horizontal(|ui| {
            if running {
                if ui.button("Detener").clicked() {
                    self.stop("detenida por el usuario");
                }
                ui.spinner();
            } else {
                let can_run = ready && !self.steps.is_empty();
                if ui.add_enabled(can_run, egui::Button::new("Ejecutar")).clicked() {
                    self.runner = Some(Runner::new(self.steps.clone()));
                    self.recorded = false;
                }
            }
            ui.checkbox(&mut self.turn_off, "Apagar los pines al terminar");
            if !ready {
                ui.label("Para ejecutar, conecta la placa con el firmware de pruebas.");
            }
        });
        match self.runner.as_ref().and_then(Runner::finished) {
            Some(true) => {
                ui.label(RichText::new("PRUEBA SUPERADA").color(PASS).size(22.0));
            }
            Some(false) => {
                ui.label(RichText::new("PRUEBA FALLIDA").color(FAIL).size(22.0));
            }
            None => {}
        }
        if !self.status.is_empty() {
            ui.label(&self.status);
        }
    }

    fn refresh(&mut self, db: &Db) {
        match db.sequences() {
            Ok(saved) => self.saved = saved,
            Err(e) => self.status = format!("Error de SQLite: {e}"),
        }
    }

    /// Descarta los resultados: ya no corresponden a lo que se ve.
    fn clear_results(&mut self) {
        self.runner = None;
        self.confirm_delete = false;
        self.status.clear();
    }

    fn file_bar(&mut self, ui: &mut egui::Ui, db: &Db) {
        ui.horizontal(|ui| {
            let mut open = None;
            egui::ComboBox::from_id_salt("guardadas")
                .selected_text("Abrir...")
                .show_ui(ui, |ui| {
                    for (id, name) in &self.saved {
                        if ui.selectable_label(self.id == Some(*id), name).clicked() {
                            open = Some((*id, name.clone()));
                        }
                    }
                    if self.saved.is_empty() {
                        ui.label("Aun no hay secuencias guardadas.");
                    }
                });
            if let Some((id, name)) = open {
                match db.load_sequence(id) {
                    Ok(steps) => {
                        self.clear_results();
                        (self.id, self.name, self.steps) = (Some(id), name, steps);
                    }
                    Err(e) => self.status = format!("No se pudo abrir: {e}"),
                }
            }
            if ui.button("Nueva").clicked() {
                self.clear_results();
                (self.id, self.name, self.steps) = (None, "Nueva prueba".into(), Vec::new());
            }
            if ui.button("Ejemplo").clicked() {
                self.clear_results();
                self.id = None;
                (self.name, self.steps) = example();
            }
            ui.add(egui::TextEdit::singleline(&mut self.name).desired_width(180.0));
            if ui.add_enabled(!self.name.trim().is_empty(), egui::Button::new("Guardar")).clicked() {
                match db.save_sequence(self.id, self.name.trim(), &self.steps) {
                    Ok(id) => {
                        self.id = Some(id);
                        self.status = "Guardada.".into();
                        self.refresh(db);
                    }
                    Err(e) => self.status = format!("No se pudo guardar: {e}"),
                }
            }
            if let Some(id) = self.id {
                let label = if self.confirm_delete { "Confirmar borrado" } else { "Borrar" };
                if ui.button(label).clicked() {
                    if !self.confirm_delete {
                        self.confirm_delete = true;
                    } else if let Err(e) = db.delete_sequence(id) {
                        self.status = format!("No se pudo borrar: {e}");
                    } else {
                        self.clear_results();
                        (self.id, self.steps) = (None, Vec::new());
                        self.refresh(db);
                    }
                }
            }
        });
    }

    fn editor(&mut self, ui: &mut egui::Ui) {
        let mut remove = None;
        let mut swap = None;
        let mut changed = false;
        let count = self.steps.len();
        for (i, step) in self.steps.iter_mut().enumerate() {
            let before = step.clone();
            ui.push_id(i, |ui| {
                ui.horizontal(|ui| {
                    ui.label(format!("{}.", i + 1));
                    let mut kind = kind_index(step);
                    egui::ComboBox::from_id_salt("tipo")
                        .selected_text(KINDS[kind])
                        .width(130.0)
                        .show_index(ui, &mut kind, KINDS.len(), |k| KINDS[k]);
                    if kind != kind_index(step) {
                        *step = new_step(kind, board::current().example().0);
                    }
                    step_fields(ui, step);
                    if ui.add_enabled(i > 0, egui::Button::new("Subir")).clicked() {
                        swap = Some(i - 1);
                    }
                    if ui.add_enabled(i + 1 < count, egui::Button::new("Bajar")).clicked() {
                        swap = Some(i);
                    }
                    if ui.button("Quitar").clicked() {
                        remove = Some(i);
                    }
                });
                // Resultado de este paso en la ultima ejecucion.
                if let Some(runner) = &self.runner {
                    if let Some(result) = runner.results.get(i) {
                        let (tag, color) = if result.passed { ("OK", PASS) } else { ("FALLO", FAIL) };
                        ui.colored_label(color, format!("      {tag}: {}", result.detail));
                    } else if runner.current() == Some(i) {
                        ui.label("      en curso...");
                    }
                }
            });
            changed |= *step != before;
        }
        if let Some(i) = swap {
            self.steps.swap(i, i + 1);
            changed = true;
        }
        if let Some(i) = remove {
            self.steps.remove(i);
            changed = true;
        }
        if ui.button("Agregar paso").clicked() {
            self.steps.push(new_step(1, board::current().example().0));
            changed = true;
        }
        if changed {
            self.clear_results();
        }
    }
}
