//! Pestana "Linea de tiempo": grafica en vivo, sesiones guardadas y CSV.

use std::collections::BTreeSet;

use eframe::egui::{self, Color32};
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
                .name(format!("GPIO {pin}")),
        );
    }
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
            ui.label("Sin datos todavia: conecta la placa y activa un pin en entrada, salida o ADC.");
            return;
        }

        ui.horizontal_wrapped(|ui| {
            ui.label("Pines:");
            for &pin in history.pins.keys() {
                let mut visible = !self.hidden.contains(&pin);
                let text = egui::RichText::new(format!("GPIO {pin}")).color(color(pin));
                if ui.checkbox(&mut visible, text).changed() {
                    if visible {
                        self.hidden.remove(&pin);
                    } else {
                        self.hidden.insert(pin);
                    }
                }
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

        // Cada sesion tiene su propio zoom guardado.
        let key = self.loaded.as_ref().map_or(0, |(id, _)| *id);
        let height = ((ui.available_height() - 50.0) / 2.0).max(120.0);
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

        ui.label("Analogico (voltios)");
        plot("analogico").show(ui, |plot_ui| {
            if let Some((from, to)) = x_range {
                plot_ui.set_plot_bounds(PlotBounds::from_min_max([from, -0.1], [to, 3.4]));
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
