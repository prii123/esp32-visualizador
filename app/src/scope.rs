//! Pestana "Onda": flancos medidos frente a la onda configurada, con zoom y cursores.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, RichText};
use egui_plot::{Line, Plot, PlotPoints, VLine};

use crate::capture::{Analysis, Capture};

const MEASURED: Color32 = Color32::from_rgb(80, 200, 120);
const CONFIGURED: Color32 = Color32::from_rgb(230, 160, 60);
const HISTORY: usize = 200;

#[derive(Default)]
pub struct Scope {
    capture: Option<Capture>,
    /// Frecuencia medida en las ultimas capturas del mismo pin.
    frequencies: VecDeque<f64>,
    repeat: bool,
    pending: Option<Instant>,
    last_request: Option<Instant>,
    /// Posiciones de los cursores A y B, en la unidad de la grafica.
    cursors: [Option<f64>; 2],
    next_cursor: usize,
    /// Cambia para volver a encuadrar la grafica.
    view: u32,
}

/// Segundos con la unidad mas comoda.
fn time_text(seconds: f64) -> String {
    let s = seconds.abs();
    if s >= 1.0 {
        format!("{seconds:.3} s")
    } else if s >= 0.001 {
        format!("{:.3} ms", seconds * 1e3)
    } else {
        format!("{:.3} us", seconds * 1e6)
    }
}

/// Onda en escalera a partir de los flancos, con x en la unidad indicada.
fn steps(edges: &[(f64, bool)], scale: f64, base: f64) -> Vec<[f64; 2]> {
    let mut points = Vec::with_capacity(edges.len() * 2);
    let mut level = edges.first().map_or(false, |e| !e.1);
    for &(t, next) in edges {
        points.push([t * scale, base + f64::from(u8::from(level))]);
        points.push([t * scale, base + f64::from(u8::from(next))]);
        level = next;
    }
    points
}

/// Flancos que deberia tener un PWM ideal, desde `start` hasta `end` segundos.
fn ideal(freq: u32, duty_percent: f32, start: f64, end: f64) -> Vec<(f64, bool)> {
    let period = 1.0 / f64::from(freq.max(1));
    let duty = f64::from(duty_percent) / 100.0;
    if duty <= 0.0 || duty >= 1.0 {
        let level = duty >= 1.0;
        return vec![(start, level), (end, level)];
    }
    let mut edges = Vec::new();
    let mut t = start;
    while t < end && edges.len() < 1_000 {
        edges.push((t, true));
        edges.push((t + duty * period, false));
        t += period;
    }
    edges
}

impl Scope {
    pub fn receive(&mut self, capture: Capture) {
        self.pending = None;
        if self.capture.as_ref().map_or(true, |c| c.pin != capture.pin) {
            self.frequencies.clear();
            self.cursors = [None, None];
            self.view += 1;
        }
        if let Some(analysis) = capture.analyze() {
            self.frequencies.push_back(analysis.frequency);
            if self.frequencies.len() > HISTORY {
                self.frequencies.pop_front();
            }
        }
        self.capture = Some(capture);
    }

    pub fn reset_connection(&mut self) {
        self.pending = None;
        self.repeat = false;
    }

    /// `configured` es (Hz, %) si el pin esta en PWM. Devuelve true para pedir una captura.
    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        pin: Option<u8>,
        can_capture: bool,
        configured: Option<(u32, f32)>,
    ) -> bool {
        let Some(pin) = pin else {
            ui.label("Elige un pin en la pestana Placa.");
            return false;
        };
        // Si la placa no contesta se permite volver a intentar.
        if self.pending.is_some_and(|t| t.elapsed() > Duration::from_secs(5)) {
            self.pending = None;
        }

        let mut request = false;
        ui.horizontal(|ui| {
            ui.heading(crate::board::label(pin));
            let free = can_capture && self.pending.is_none();
            request = ui.add_enabled(free, egui::Button::new("Capturar")).clicked();
            ui.add_enabled(can_capture, egui::Checkbox::new(&mut self.repeat, "Repetir cada segundo"));
            if ui.button("Reencuadrar").clicked() {
                self.view += 1;
            }
            if self.pending.is_some() {
                ui.spinner();
            }
        });
        if !can_capture {
            ui.label("Conecta y pon el pin en PWM, Salida o Entrada.");
        }
        let due = self.last_request.map_or(true, |t| t.elapsed() >= Duration::from_secs(1));
        request |= self.repeat && can_capture && self.pending.is_none() && due;
        if request {
            self.pending = Some(Instant::now());
            self.last_request = self.pending;
        }

        match self.capture.take() {
            Some(capture) if capture.pin == pin => {
                self.show(ui, &capture, configured);
                self.capture = Some(capture);
            }
            other => {
                self.capture = other;
                ui.label("Pulsa Capturar para medir este pin.");
            }
        }
        request
    }

    fn show(&mut self, ui: &mut egui::Ui, capture: &Capture, configured: Option<(u32, f32)>) {
        let Some(&(last, _)) = capture.edges.last() else {
            ui.label("No hubo ningun cambio en 3 s: el pin esta fijo (o el ciclo es 0 % o 100 %).");
            return;
        };
        let analysis = capture.analyze();
        self.measurements(ui, analysis.as_ref(), configured);

        // La unidad se elige segun lo que dura la captura.
        let (scale, unit) = if last < 0.005 {
            (1e6, "us")
        } else if last < 5.0 {
            (1e3, "ms")
        } else {
            (1.0, "s")
        };

        ui.label("Verde: medida. Naranja: configurada (arriba). Rueda: mover; Ctrl+rueda: zoom; clic: cursores.");
        let plot = Plot::new(("onda", self.view, unit))
            .height(220.0)
            .show_axes([true, false])
            .x_axis_label(unit);
        let response = plot.show(ui, |plot_ui| {
            plot_ui.line(
                Line::new(PlotPoints::from(steps(&capture.edges, scale, 0.0)))
                    .color(MEASURED)
                    .width(1.5_f32),
            );
            if let Some((freq, duty)) = configured {
                // Alineada con la primera subida medida para poder compararlas.
                let start = capture.edges.iter().find(|e| e.1).map_or(0.0, |e| e.0);
                let edges = ideal(freq, duty, start, last.max(start));
                plot_ui.line(
                    Line::new(PlotPoints::from(steps(&edges, scale, 1.5)))
                        .color(CONFIGURED)
                        .width(1.5_f32),
                );
            }
            for (cursor, color) in self.cursors.iter().zip([Color32::WHITE, Color32::LIGHT_BLUE]) {
                if let Some(x) = *cursor {
                    plot_ui.vline(VLine::new(x).color(color));
                }
            }
            plot_ui.pointer_coordinate()
        });
        if response.response.clicked() {
            if let Some(point) = response.inner {
                self.cursors[self.next_cursor] = Some(point.x);
                self.next_cursor = 1 - self.next_cursor;
            }
        }
        if let [Some(a), Some(b)] = self.cursors {
            let delta = (b - a).abs() / scale;
            let inverse = if delta > 0.0 { format!("  ({:.1} Hz)", 1.0 / delta) } else { String::new() };
            ui.label(RichText::new(format!("Entre cursores: {}{inverse}", time_text(delta))).strong());
        }

        if let Some(analysis) = analysis {
            ui.label("Periodo de cada ciclo (us): un pico es un ciclo distinto a los demas");
            let periods: PlotPoints = analysis
                .periods
                .iter()
                .enumerate()
                .map(|(i, &p)| [i as f64 + 1.0, p * 1e6])
                .collect();
            Plot::new(("periodos", self.view))
                .height(130.0)
                .include_y(analysis.min_period * 1e6 * 0.99)
                .include_y(analysis.max_period * 1e6 * 1.01)
                .show(ui, |plot_ui| plot_ui.line(Line::new(periods).color(MEASURED)));
        }
        if self.frequencies.len() > 1 {
            ui.label("Frecuencia medida en cada captura (Hz)");
            let values: PlotPoints = self
                .frequencies
                .iter()
                .enumerate()
                .map(|(i, &f)| [i as f64 + 1.0, f])
                .collect();
            Plot::new(("frecuencias", self.view))
                .height(130.0)
                .show(ui, |plot_ui| plot_ui.line(Line::new(values).color(MEASURED)));
        }
    }

    fn measurements(&self, ui: &mut egui::Ui, analysis: Option<&Analysis>, configured: Option<(u32, f32)>) {
        let Some(a) = analysis else {
            ui.label("No hay un ciclo completo: con menos de 1 Hz o con pulsos sueltos no se puede medir.");
            return;
        };
        egui::Grid::new("medidas").striped(true).spacing([24.0, 4.0]).show(ui, |ui| {
            ui.label("");
            ui.label(RichText::new("Medido").color(MEASURED));
            ui.label(RichText::new("Configurado").color(CONFIGURED));
            ui.end_row();

            let wanted = |f: &dyn Fn(u32, f64) -> String| {
                configured.map_or("--".to_string(), |(hz, duty)| f(hz, f64::from(duty)))
            };
            let vmax = f64::from(crate::board::current().vmax());
            let rows = [
                ("Frecuencia", format!("{:.2} Hz", a.frequency), wanted(&|hz, _| format!("{hz} Hz"))),
                ("Ciclo", format!("{:.2} %", a.duty_percent), wanted(&|_, d| format!("{d:.1} %"))),
                (
                    "Tiempo en alto",
                    time_text(a.high),
                    wanted(&|hz, d| time_text(d / 100.0 / f64::from(hz.max(1)))),
                ),
                (
                    "Periodo min / max",
                    format!("{} / {}", time_text(a.min_period), time_text(a.max_period)),
                    wanted(&|hz, _| time_text(1.0 / f64::from(hz.max(1)))),
                ),
                (
                    "Voltaje promedio estimado",
                    format!("{:.2} V", vmax * a.duty_percent / 100.0),
                    wanted(&|_, d| format!("{:.2} V", vmax * d / 100.0)),
                ),
            ];
            for (name, measured, target) in rows {
                ui.label(name);
                ui.label(measured);
                ui.label(target);
                ui.end_row();
            }
        });
        ui.label(format!("Ciclos medidos: {}", a.periods.len()));
        if a.lost > 0 {
            ui.colored_label(
                Color32::YELLOW,
                format!("Se perdieron flancos ({}): hay pulsos demasiado cortos para medirlos.", a.lost),
            );
        }
    }
}
