//! Pestana "Linea de tiempo": grafica en vivo, sesiones guardadas y CSV.

use std::collections::BTreeSet;
use std::time::Duration;

use eframe::egui::{self, Color32, RichText};
use egui_plot::{Legend, Line, Plot, PlotBounds, PlotPoints, PlotUi};

use crate::db::{Db, SessionInfo};
use crate::history::{History, Kind};

const WINDOWS: [(f64, &str); 4] = [(10.0, "10 s"), (30.0, "30 s"), (60.0, "1 min"), (300.0, "5 min")];

/// Alto de cada carril digital.
const ROW: f64 = 1.5;

pub struct Timeline {
    pub live: History,
    /// Sesion antigua que se esta revisando; None muestra la actual.
    loaded: Option<(i64, History)>,
    sessions: Vec<SessionInfo>,
    hidden: BTreeSet<u8>,
    window: f64,
    paused_at: Option<f64>,
    status: String,
}

impl Default for Timeline {
    fn default() -> Self {
        Self {
            live: History::default(),
            loaded: None,
            sessions: Vec::new(),
            hidden: BTreeSet::new(),
            window: 30.0,
            paused_at: None,
            status: String::new(),
        }
    }
}

/// El mismo color para un pin en las dos graficas.
fn color(pin: u8) -> Color32 {
    let hue = (f32::from(pin) * 0.618_034).fract();
    egui::ecolor::Hsva::new(hue, 0.7, 0.9, 1.0).into()
}

fn draw(plot_ui: &mut PlotUi, history: &History, pin: u8, kind: Kind, end: f64, offset: f64) {
    for segment in history.steps(pin, kind, end) {
        let points: Vec<[f64; 2]> = segment.iter().map(|&[t, v]| [t, v + offset]).collect();
        plot_ui.line(
            Line::new(PlotPoints::from(points))
                .color(color(pin))
                .width(2.0_f32)
                .name(crate::board::label(pin)),
        );
    }
}

/// Tres periodos de la onda calculada con la frecuencia y el ciclo configurados.
fn waveform(ui: &mut egui::Ui, duty_percent: f64, color: Color32) {
    const PERIODS: usize = 3;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(130.0, 34.0), egui::Sense::hover());
    let (high, low) = (rect.top() + 3.0, rect.bottom() - 3.0);
    let period = rect.width() / PERIODS as f32;
    let duty = (duty_percent / 100.0).clamp(0.0, 1.0) as f32;

    let mut points = Vec::new();
    for i in 0..PERIODS {
        let start = rect.left() + i as f32 * period;
        let fall = start + duty * period;
        if duty > 0.0 {
            points.push(egui::pos2(start, high));
            points.push(egui::pos2(fall, high));
        }
        if duty < 1.0 {
            points.push(egui::pos2(fall, low));
            points.push(egui::pos2(start + period, low));
        }
    }
    ui.painter()
        .add(egui::Shape::line(points, egui::Stroke::new(2.0_f32, color)));
}

fn duration_text(ms: f64) -> String {
    if ms < 1.0 {
        format!("{:.1} us", ms * 1000.0)
    } else {
        format!("{ms:.2} ms")
    }
}

/// Estado actual de un pin; la casilla lo muestra u oculta en las graficas.
fn card(ui: &mut egui::Ui, history: &History, pin: u8, end: f64, hidden: &mut BTreeSet<u8>) {
    let Some(stats) = history.stats(pin, end) else { return };
    ui.group(|ui| {
        ui.vertical(|ui| {
            ui.set_width(130.0);
            let mut visible = !hidden.contains(&pin);
            let title = RichText::new(crate::board::label(pin)).color(color(pin)).strong();
            if ui.checkbox(&mut visible, title).changed() {
                if visible {
                    hidden.remove(&pin);
                } else {
                    hidden.insert(pin);
                }
            }
            let (value, detail) = match stats.current {
                Some((Kind::Digital, v)) => (
                    if v > 0.5 { "HIGH" } else { "LOW" }.to_string(),
                    format!("{} cambios", stats.changes),
                ),
                Some((Kind::Analog, v)) => (
                    format!("{v:.2} V"),
                    format!("{:.2} a {:.2} V", stats.min, stats.max),
                ),
                Some((Kind::Pwm, v)) => (format!("{v:.1} %"), format!("PWM a {} Hz", stats.freq)),
                None => ("--".to_string(), "sin registrar".to_string()),
            };
            ui.label(RichText::new(value).size(26.0));
            ui.label(detail);
            if let Some((Kind::Pwm, duty)) = stats.current {
                waveform(ui, duty, color(pin));
                let period = 1000.0 / f64::from(stats.freq.max(1));
                ui.label(format!("alto {}", duration_text(period * duty / 100.0)));
                ui.label(format!("periodo {}", duration_text(period)));
            }
            ui.label(format!("estable hace {:.1} s", stats.since));
        });
    });
}

impl Timeline {
    pub fn start_session(&mut self) {
        self.live = History::default();
        self.loaded = None;
        self.paused_at = None;
        self.status.clear();
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, db: &Db, session: i64) {
        self.toolbar(ui, db, session);

        let history = self.loaded.as_ref().map_or(&self.live, |(_, h)| h);
        // En vivo la ventana avanza sola; en pausa o en una sesion antigua se puede mover.
        let follow = self.loaded.is_none() && self.paused_at.is_none();
        let end = match (&self.loaded, self.paused_at) {
            (None, Some(t)) => t,
            _ => history.now(),
        };
        if history.pins.is_empty() {
            ui.label("Sin datos todavia: conecta la placa y activa un pin.");
            return;
        }

        // Cuadros seguidos para que la grafica avance sin saltos.
        if follow && history.is_running() {
            ui.ctx().request_repaint_after(Duration::from_millis(33));
        }

        ui.horizontal_wrapped(|ui| {
            for &pin in history.pins.keys() {
                card(ui, history, pin, end, &mut self.hidden);
            }
        });

        let visible = |kind| -> Vec<u8> {
            history
                .pins
                .keys()
                .copied()
                .filter(|&p| !self.hidden.contains(&p) && history.has(p, kind))
                .collect()
        };
        let digital = visible(Kind::Digital);
        let analog = visible(Kind::Analog);
        let pwm = visible(Kind::Pwm);

        // Cada sesion tiene su propio zoom guardado.
        let key = self.loaded.as_ref().map_or(0, |(id, _)| *id);
        let plots = if pwm.is_empty() { 2.0 } else { 3.0 };
        let height = ((ui.available_height() - 25.0 * plots) / plots).max(110.0);
        let x_range = follow.then(|| ((end - self.window).max(0.0), end.max(self.window)));
        let plot = |name: &str| {
            Plot::new((name.to_string(), key))
                .height(height)
                .legend(Legend::default())
                .link_axis(egui::Id::new(("tiempo", key)), true, false)
                .allow_drag(!follow)
                .allow_zoom(!follow)
                .allow_scroll(!follow)
                .allow_boxed_zoom(!follow)
                .x_axis_label("segundos")
        };

        ui.label("Digital (arriba de cada carril = HIGH)");
        plot("digital").show_axes([true, false]).show(ui, |plot_ui| {
            if let Some((from, to)) = x_range {
                let top = ROW * digital.len().max(1) as f64;
                plot_ui.set_plot_bounds(PlotBounds::from_min_max([from, -0.25], [to, top]));
            }
            // El primer pin queda arriba.
            for (row, &pin) in digital.iter().rev().enumerate() {
                draw(plot_ui, history, pin, Kind::Digital, end, row as f64 * ROW);
            }
        });

        if !pwm.is_empty() {
            ui.label("PWM: ciclo de trabajo (%)");
            plot("pwm").show(ui, |plot_ui| {
                if let Some((from, to)) = x_range {
                    plot_ui.set_plot_bounds(PlotBounds::from_min_max([from, -3.0], [to, 105.0]));
                }
                for &pin in &pwm {
                    draw(plot_ui, history, pin, Kind::Pwm, end, 0.0);
                }
            });
        }

        ui.label("Analogico (voltios)");
        plot("analogico").show(ui, |plot_ui| {
            if let Some((from, to)) = x_range {
                plot_ui.set_plot_bounds(PlotBounds::from_min_max([from, -0.1], [to, f64::from(crate::board::current().vmax()) + 0.1]));
            }
            for &pin in &analog {
                draw(plot_ui, history, pin, Kind::Analog, end, 0.0);
            }
        });
    }

    fn toolbar(&mut self, ui: &mut egui::Ui, db: &Db, session: i64) {
        ui.horizontal(|ui| {
            let current = match &self.loaded {
                Some((id, _)) => format!("Sesion {id}"),
                None => "En vivo".to_string(),
            };
            let mut choice: Option<Option<i64>> = None;
            let combo = egui::ComboBox::from_id_salt("sesion")
                .selected_text(current)
                .width(260.0)
                .show_ui(ui, |ui| {
                    if ui.selectable_label(self.loaded.is_none(), "En vivo").clicked() {
                        choice = Some(None);
                    }
                    for s in &self.sessions {
                        let text = format!("{}: {} ({}, {} datos)", s.id, s.started_at, s.port, s.events);
                        let selected = self.loaded.as_ref().is_some_and(|(id, _)| *id == s.id);
                        if ui.selectable_label(selected, text).clicked() {
                            choice = Some(Some(s.id));
                        }
                    }
                });
            // La lista se consulta al abrir el desplegable.
            if combo.response.clicked() {
                match db.sessions() {
                    Ok(sessions) => self.sessions = sessions,
                    Err(e) => self.status = format!("Error de SQLite: {e}"),
                }
            }
            match choice {
                Some(None) => self.loaded = None,
                Some(Some(id)) => match db.history(id) {
                    Ok(history) => self.loaded = Some((id, history)),
                    Err(e) => self.status = format!("Error de SQLite: {e}"),
                },
                None => {}
            }

            if self.loaded.is_none() {
                let label = if self.paused_at.is_some() { "Reanudar" } else { "Pausar" };
                if ui.button(label).clicked() {
                    self.paused_at = match self.paused_at {
                        Some(_) => None,
                        None => Some(self.live.now()),
                    };
                }
                for (seconds, text) in WINDOWS {
                    ui.selectable_value(&mut self.window, seconds, text);
                }
            }

            let (id, history) = match &self.loaded {
                Some((id, h)) => (*id, h),
                None => (session, &self.live),
            };
            if ui.add_enabled(!history.pins.is_empty(), egui::Button::new("Exportar CSV")).clicked() {
                self.status = export(id, history);
            }
        });
        if !self.status.is_empty() {
            ui.label(&self.status);
        }
    }
}

fn export(session: i64, history: &History) -> String {
    let path = std::path::Path::new("exports").join(format!("sesion-{session}.csv"));
    let result = std::fs::create_dir_all("exports").and_then(|()| std::fs::write(&path, history.to_csv()));
    match result {
        Ok(()) => {
            let full = std::env::current_dir().map(|d| d.join(&path)).unwrap_or(path);
            format!("Guardado en {}", full.display())
        }
        Err(e) => format!("No se pudo exportar: {e}"),
    }
}
