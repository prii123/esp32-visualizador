// El ejecutable final no abre una ventana de consola.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod board;
mod capture;
mod db;
mod history;
mod link;
mod program;
mod scope;
mod sequence;
mod tests_tab;
mod timeline;

use std::collections::{BTreeMap, VecDeque};
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, RichText};
use serde_json::json;

use board::{Board, Slot};
use capture::Capture;
use link::{Event, Incoming, Link};
use program::{Program, System};
use scope::Scope;
use tests_tab::TestsTab;
use timeline::Timeline;

const MODES: [(&str, &str); 7] = [
    ("off", "Apagado"),
    ("input", "Entrada"),
    ("input_pullup", "Entrada pull-up"),
    ("input_pulldown", "Entrada pull-down"),
    ("output", "Salida"),
    ("adc", "Analogico (ADC)"),
    ("pwm", "PWM"),
];

const FIRMWARE_VERSION: u32 = 4;

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Board,
    Timeline,
    Scope,
    Tests,
    Program,
}

struct PinState {
    mode: String,
    value: u16,
    mv: u32,
    freq: u32,
    duty: f32,
}

struct App {
    db: db::Db,
    ports: Vec<String>,
    port: String,
    last_scan: Instant,
    link: Option<Link>,
    session: i64,
    ready: bool,
    last_hello: Instant,
    pins: BTreeMap<u8, PinState>,
    selected: Option<u8>,
    // Posicion de los deslizadores PWM del pin elegido.
    pwm_freq: u32,
    pwm_duty: f32,
    last_pwm_send: Instant,
    console: VecDeque<String>,
    tab: Tab,
    timeline: Timeline,
    scope: Scope,
    tests: TestsTab,
    /// El firmware es un programa tuyo: solo se mira.
    observer: bool,
    names: BTreeMap<u8, String>,
    program: Program,
}

fn list_ports() -> Vec<String> {
    serialport::available_ports()
        .map(|ports| ports.into_iter().map(|p| p.port_name).collect())
        .unwrap_or_default()
}

impl App {
    fn new(db: db::Db) -> Self {
        let ports = list_ports();
        Self {
            tests: TestsTab::new(&db),
            observer: false,
            names: BTreeMap::new(),
            program: Program::default(),
            db,
            port: ports.first().cloned().unwrap_or_default(),
            ports,
            last_scan: Instant::now(),
            link: None,
            session: 0,
            ready: false,
            last_hello: Instant::now(),
            pins: BTreeMap::new(),
            selected: None,
            pwm_freq: 1000,
            pwm_duty: 0.0,
            last_pwm_send: Instant::now(),
            console: VecDeque::new(),
            tab: Tab::Board,
            timeline: Timeline::default(),
            scope: Scope::default(),
        }
    }

    /// Busca puertos cada segundo y elige el que se acabe de conectar.
    fn scan_ports(&mut self) {
        if self.link.is_some() || self.last_scan.elapsed() < Duration::from_secs(1) {
            return;
        }
        self.last_scan = Instant::now();
        let ports = list_ports();
        if let Some(new) = ports.iter().find(|p| !self.ports.contains(p)) {
            self.port = new.clone();
        } else if !ports.contains(&self.port) {
            self.port = ports.first().cloned().unwrap_or_default();
        }
        self.ports = ports;
    }

    fn print(&mut self, text: String) {
        self.console.push_back(text);
        if self.console.len() > 200 {
            self.console.pop_front();
        }
    }

    fn record(&mut self, direction: &str, line: &str) {
        if line.starts_with("{\"evt\":\"sys\"") {
            return;
        }
        if let Err(e) = self.db.log(self.session, direction, line) {
            self.print(format!("Error de SQLite: {e}"));
        }
        let short: String = line.chars().take(160).collect();
        let more = if short.len() < line.len() { " ..." } else { "" };
        self.print(format!("{direction}  {short}{more}"));
    }

    fn send(&mut self, cmd: serde_json::Value) {
        let line = cmd.to_string();
        if let Some(link) = &self.link {
            if link.tx.send(line.clone()).is_ok() {
                self.record("tx", &line);
            }
        }
    }

    fn connect(&mut self, ctx: &egui::Context) {
        match link::connect(&self.port, ctx.clone()) {
            Ok(link) => match self.db.new_session(&self.port) {
                Ok(id) => {
                    self.session = id;
                    self.link = Some(link);
                    self.ready = false;
                    self.last_hello = Instant::now();
                    self.pins.clear();
                    self.forget_program();
                    self.timeline.start_session();
                }
                Err(e) => self.print(format!("Error de SQLite: {e}")),
            },
            Err(e) => self.print(format!("No se pudo abrir {}: {e}", self.port)),
        }
    }

    fn set_board(&mut self, new: Board) {
        if new != board::current() {
            board::set_current(new);
            self.selected = None;
        }
    }

    fn forget_program(&mut self) {
        self.observer = false;
        self.names.clear();
        self.program = Program::default();
    }

    fn disconnect(&mut self) {
        self.forget_program();
        self.timeline.live.stop();
        self.scope.reset_connection();
        self.tests.stop("se perdio la conexion");
        self.link = None;
        self.ready = false;
        self.pins.clear();
    }

    /// Copia a los deslizadores lo que la placa dice tener.
    fn sync_pwm(&mut self, pin: u8) {
        let (freq, duty) = match self.pins.get(&pin) {
            Some(s) if s.mode == "pwm" => (s.freq, s.duty),
            _ => (1000, 0.0),
        };
        self.pwm_freq = freq;
        self.pwm_duty = duty;
    }

    fn poll(&mut self) {
        let incoming: Vec<Incoming> = match &self.link {
            Some(link) => link.rx.try_iter().collect(),
            None => return,
        };
        for message in incoming {
            match message {
                Incoming::Line(line) => {
                    self.record("rx", &line);
                    // Lo que no es del protocolo (logs de arranque) solo se muestra.
                    match serde_json::from_str::<Event>(&line) {
                        Ok(Event::Hello { ver, mode, board }) => {
                            self.forget_program();
                            self.set_board(Board::from_id(&board));
                            self.observer = mode == "observer";
                            if ver < FIRMWARE_VERSION {
                                self.print("Firmware antiguo: vuelve a cargarlo en la placa.".into());
                            }
                            self.ready = true;
                            self.pins.clear();
                            self.tests.stop("la placa se reinicio");
                            self.send(json!({"cmd": "state"}));
                        }
                        Ok(Event::Pin { pin, mode, value, mv, freq, duty, t }) => {
                            self.timeline.live.push(t, pin, &mode, value, mv, freq, duty);
                            // Al entrar en PWM (o al reconectar) se sincronizan los deslizadores.
                            let new_pwm = mode == "pwm"
                                && self.pins.get(&pin).map_or(true, |s| s.mode != "pwm");
                            self.pins.insert(pin, PinState { mode, value, mv, freq, duty });
                            self.tests.on_pin(pin, &self.pins);
                            if new_pwm && self.selected == Some(pin) {
                                self.sync_pwm(pin);
                            }
                        }
                        Ok(Event::Watch { pin, name }) => {
                            self.names.insert(pin, name);
                        }
                        Ok(Event::Step { name, us }) => self.program.step(name, us),
                        Ok(Event::Sys { uptime, heap, min_heap, reset, tasks }) => {
                            self.program.system =
                                Some(System { uptime_ms: uptime, heap, min_heap, reset, tasks });
                        }
                        Ok(Event::Capture { pin, res, levels, edges }) => {
                            self.scope.receive(Capture::new(pin, res, &levels, &edges));
                        }
                        Ok(Event::Error { msg }) => {
                            self.tests.on_error(&msg);
                            self.print(format!("La placa dice: {msg}"));
                        }
                        Err(_) => {}
                    }
                }
                Incoming::Closed(reason) => {
                    self.print(format!("Conexion cerrada: {reason}"));
                    self.disconnect();
                }
            }
        }
        // Reintenta el saludo hasta que el firmware conteste.
        if self.link.is_some() && !self.ready && self.last_hello.elapsed() > Duration::from_secs(1) {
            self.last_hello = Instant::now();
            self.send(json!({"cmd": "hello"}));
        }
    }

    fn scope_tab(&mut self, ui: &mut egui::Ui) {
        let state = self.selected.and_then(|p| self.pins.get(&p));
        let can_capture = self.ready && !self.tests.is_running() && state.is_some_and(|s| s.mode != "off" && s.mode != "adc")
            && self.selected.is_some_and(|p| board::current().can_capture(p));
        let configured = state.filter(|s| s.mode == "pwm").map(|s| (s.freq, s.duty));
        let selected = self.selected;
        let request = egui::ScrollArea::vertical()
            .show(ui, |ui| self.scope.ui(ui, selected, can_capture, configured))
            .inner;
        if let (true, Some(pin)) = (request, selected) {
            self.send(json!({"cmd": "capture", "pin": pin}));
        }
    }

    fn pin_button(&mut self, ui: &mut egui::Ui, slot: Slot) {
        let size = egui::vec2(170.0, 26.0);
        match slot {
            Slot::Fixed(name) => {
                ui.add_enabled(false, egui::Button::new(name).min_size(size));
            }
            Slot::Gpio(pin) => {
                let board = board::current();
                let name = board.label(pin);
                let (text, fill) = match self.pins.get(&pin) {
                    _ if board.is_reserved(pin) => (format!("{name}  USB"), None),
                    Some(s) if s.mode == "adc" => (
                        format!("{name}  ADC  {:.2} V", s.mv as f32 / 1000.0),
                        Some(Color32::from_rgb(40, 90, 160)),
                    ),
                    Some(s) if s.mode == "pwm" => (
                        format!("{name}  PWM  {:.1}%", s.duty),
                        Some(Color32::from_rgb(150, 90, 30)),
                    ),
                    Some(s) if s.mode != "off" => {
                        let dir = if s.mode == "output" { "OUT" } else { "IN" };
                        let (level, color) = if s.value == 1 {
                            ("HIGH", Color32::from_rgb(30, 140, 70))
                        } else {
                            ("LOW", Color32::from_rgb(70, 70, 90))
                        };
                        (format!("{name}  {dir}  {level}"), Some(color))
                    }
                    _ => (name.clone(), None),
                };
                // En modo observador se antepone el nombre que le diste.
                let text = match self.names.get(&pin) {
                    Some(name) => {
                        let short: String = name.chars().take(8).collect();
                        text.replacen(&board.label(pin), &format!("{pin} {short}"), 1)
                    }
                    None => text,
                };
                let mut button = egui::Button::new(text)
                    .min_size(size)
                    .selected(self.selected == Some(pin));
                if let Some(color) = fill {
                    button = button.fill(color);
                }
                let hint = self.names.get(&pin).cloned();
                let mut response = ui.add_enabled(!board.is_reserved(pin), button);
                if let Some(name) = hint {
                    response = response.on_hover_text(name);
                }
                if response.clicked() {
                    self.selected = Some(pin);
                    self.sync_pwm(pin);
                }
            }
        }
    }

    fn controls(&mut self, ui: &mut egui::Ui) {
        let Some(pin) = self.selected else {
            ui.label("Elige un pin de la placa.");
            return;
        };
        let board = board::current();
        ui.heading(board.label(pin));
        if self.observer {
            match self.names.get(&pin) {
                Some(name) => {
                    ui.label(RichText::new(name).strong());
                    let mode = self.pins.get(&pin).map_or("sin datos", |s| s.mode.as_str());
                    ui.label(format!("Modo: {mode}"));
                    if mode == "adc" {
                        let mv = self.pins.get(&pin).map_or(0, |s| s.mv);
                        ui.label(RichText::new(format!("{:.2} V", mv as f32 / 1000.0)).size(32.0));
                    }
                }
                None => {
                    ui.label("Tu programa no observa este pin.");
                }
            }
            ui.label("Modo observador: la app no cambia nada.");
            return;
        }
        if let Some(warning) = board.warning(pin) {
            ui.colored_label(Color32::YELLOW, warning);
        }

        let current = self.pins.get(&pin).map_or("off", |s| s.mode.as_str()).to_string();
        ui.add_enabled_ui(self.ready && !self.tests.is_running(), |ui| {
            ui.label("Modo");
            for (mode, label) in MODES {
                let valid = board.supports(pin, mode);
                let radio = egui::RadioButton::new(current == mode, label);
                if ui.add_enabled(valid, radio).clicked() {
                    self.send(json!({"cmd": "mode", "pin": pin, "mode": mode}));
                }
            }
            ui.separator();
            match current.as_str() {
                "output" => self.output_controls(ui, pin),
                "adc" => self.adc_view(ui, pin),
                "pwm" => self.pwm_controls(ui, pin),
                _ => {}
            }
        });
    }

    fn output_controls(&mut self, ui: &mut egui::Ui, pin: u8) {
        ui.horizontal(|ui| {
            if ui.button("Mandar HIGH").clicked() {
                self.send(json!({"cmd": "write", "pin": pin, "value": 1}));
            }
            if ui.button("Mandar LOW").clicked() {
                self.send(json!({"cmd": "write", "pin": pin, "value": 0}));
            }
        });
    }

    fn adc_view(&mut self, ui: &mut egui::Ui, pin: u8) {
        let Some(state) = self.pins.get(&pin) else { return };
        let volts = state.mv as f32 / 1000.0;
        ui.label(RichText::new(format!("{volts:.2} V")).size(32.0));
        ui.add(egui::ProgressBar::new(volts / 3.3));
        ui.label(format!("Lectura cruda: {} de {}", state.value, board::current().adc_max()));
        ui.label("Aproximado: pierde precision cerca de 0 V y de 3.3 V.");
        ui.colored_label(Color32::YELLOW, "Nunca mas de 3.3 V en el pin.");
    }

    fn pwm_controls(&mut self, ui: &mut egui::Ui, pin: u8) {
        ui.label("Frecuencia");
        let freq = ui.add(
            egui::Slider::new(&mut self.pwm_freq, 1..=board::current().pwm_max_hz())
                .logarithmic(true)
                .suffix(" Hz"),
        );
        ui.label("Ciclo de trabajo");
        let duty = ui.add(
            egui::Slider::new(&mut self.pwm_duty, 0.0..=100.0)
                .fixed_decimals(1)
                .suffix(" %"),
        );
        let servo = ui.button("Preajuste servo (50 Hz, centro)").clicked();
        if servo {
            self.pwm_freq = 50;
            self.pwm_duty = 7.5;
        }

        // Mientras se arrastra se limita el envio; al soltar se manda el valor final.
        let changed = freq.changed() || duty.changed();
        let released = freq.drag_stopped() || duty.drag_stopped();
        let throttled = self.last_pwm_send.elapsed() >= Duration::from_millis(100);
        let dragging = freq.dragged() || duty.dragged();
        if servo || released || (changed && (!dragging || throttled)) {
            self.last_pwm_send = Instant::now();
            // Redondeo a un decimal, que es lo que se muestra y devuelve la placa.
            let duty = (f64::from(self.pwm_duty) * 10.0).round() / 10.0;
            self.send(json!({"cmd": "pwm", "pin": pin, "freq": self.pwm_freq, "duty": duty}));
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.scan_ports();
        self.poll();
        for command in self.tests.tick(&self.db, &self.pins) {
            self.send(command);
        }
        let wait = if self.tests.is_running() { 20 } else { 200 };
        ctx.request_repaint_after(Duration::from_millis(wait));

        egui::TopBottomPanel::top("connection").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.add_enabled_ui(self.link.is_none(), |ui| {
                    egui::ComboBox::from_label("Puerto")
                        .selected_text(self.port.clone())
                        .show_ui(ui, |ui| {
                            for name in &self.ports {
                                ui.selectable_value(&mut self.port, name.clone(), name);
                            }
                        });
                });
                ui.add_enabled_ui(self.link.is_none(), |ui| {
                    // La placa se detecta al conectar; aqui solo se previsualiza.
                    let mut chosen = board::current();
                    egui::ComboBox::from_id_salt("placa")
                        .selected_text(chosen.name())
                        .width(170.0)
                        .show_ui(ui, |ui| {
                            for b in Board::ALL {
                                ui.selectable_value(&mut chosen, b, b.name());
                            }
                        });
                    self.set_board(chosen);
                });
                if self.link.is_some() {
                    if ui.button("Desconectar").clicked() {
                        self.disconnect();
                    }
                } else if ui.add_enabled(!self.port.is_empty(), egui::Button::new("Conectar")).clicked() {
                    self.connect(ctx);
                }
                ui.label(match (&self.link, self.ready) {
                    (None, _) if self.ports.is_empty() => "No hay puertos: conecta la placa",
                    (None, _) => "Sin conexion",
                    (Some(_), false) => "Esperando al firmware...",
                    (Some(_), true) if self.observer => "Conectado (observando tu programa)",
                    (Some(_), true) => "Conectado",
                });
            });
        });

        egui::TopBottomPanel::bottom("console")
            .resizable(true)
            .default_height(160.0)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .stick_to_bottom(true)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        for line in &self.console {
                            ui.label(RichText::new(line).monospace());
                        }
                    });
            });

        egui::SidePanel::right("controls")
            .min_width(280.0)
            .show(ctx, |ui| self.controls(ui));

        egui::CentralPanel::default().show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.tab, Tab::Board, "Placa");
                ui.selectable_value(&mut self.tab, Tab::Timeline, "Linea de tiempo");
                ui.selectable_value(&mut self.tab, Tab::Scope, "Onda");
                ui.selectable_value(&mut self.tab, Tab::Tests, "Pruebas");
                ui.selectable_value(&mut self.tab, Tab::Program, "Programa");
            });
            ui.separator();
            match self.tab {
                Tab::Board => {}
                Tab::Timeline => {
                    self.timeline.ui(ui, &self.db, self.session);
                    return;
                }
                Tab::Scope => {
                    self.scope_tab(ui);
                    return;
                }
                Tab::Tests => {
                    // Una prueba manda comandos, y observando no se admiten.
                    let can_run = self.ready && !self.observer;
                    egui::ScrollArea::both().show(ui, |ui| self.tests.ui(ui, &self.db, can_run));
                    return;
                }
                Tab::Program => {
                    egui::ScrollArea::both().show(ui, |ui| self.program.ui(ui));
                    return;
                }
            }
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.heading(board::current().name());
                egui::Grid::new("board").spacing([40.0, 4.0]).show(ui, |ui| {
                    let (left, right) = board::current().layout();
                    for (left, right) in left.into_iter().zip(right) {
                        self.pin_button(ui, left);
                        self.pin_button(ui, right);
                        ui.end_row();
                    }
                });
                ui.label("USB abajo");
            });
        });
    }
}

fn main() -> eframe::Result {
    let db = db::Db::open("esp32-monitor.db").expect("no se pudo abrir la base de datos");
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1000.0, 760.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Monitor ESP32 / ESP8266",
        options,
        Box::new(|_cc| Ok(Box::new(App::new(db)))),
    )
}
