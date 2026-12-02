// El ejecutable final no abre una ventana de consola.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod board;
mod board_view;
mod capture;
mod control;
mod db;
mod erase;
mod espnow;
mod history;
mod library;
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

use board::Board;
use capture::Capture;
use control::Control;
use erase::Eraser;
use espnow::EspNow;
use library::LibraryTab;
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
    Library,
    Control,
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
    library: LibraryTab,
    eraser: Eraser,
    control: Control,
    /// None hasta que tu programa informe actividad.
    espnow: Option<EspNow>,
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
            library: LibraryTab::default(),
            eraser: Eraser::default(),
            control: Control::default(),
            espnow: None,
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
        if line.starts_with("{\"evt\":\"sys\"") || line.starts_with("{\"evt\":\"value\"") {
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
        // La velocidad sale de la placa elegida en el selector.
        match link::connect(&self.port, board::current().baud(), ctx.clone()) {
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
        self.espnow = None;
        self.control = Control::default();
    }

    fn disconnect(&mut self) {
        if self.control.is_remote() {
            self.send(json!({"cmd": "remote", "on": false}));
        }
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
                        Ok(Event::Espnow { tx, fail, rx, tx_peer, rx_peer, rx_len }) => {
                            let activity = self.espnow.get_or_insert_with(EspNow::default);
                            activity.update(tx, fail, rx);
                            activity.tx_peer = tx_peer;
                            activity.rx_peer = rx_peer;
                            activity.rx_len = rx_len;
                        }
                        Ok(Event::Control { name, min, max, value }) => {
                            self.control.knob(name, min, max, value);
                        }
                        Ok(Event::Value { name, value }) => self.control.reading(name, value),
                        Ok(Event::Remote { on }) => self.control.set_remote(on),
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
            && self.selected.is_some_and(|p| board::current().can_capture(p))
            && !(self.observer && board::current() == Board::Esp8266);
        let configured = state.filter(|s| s.mode == "pwm").map(|s| (s.freq, s.duty));
        let selected = self.selected;
        let request = egui::ScrollArea::vertical()
            .show(ui, |ui| self.scope.ui(ui, selected, can_capture, configured))
            .inner;
        if let (true, Some(pin)) = (request, selected) {
            self.send(json!({"cmd": "capture", "pin": pin}));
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
        let vmax = board::current().vmax();
        ui.add(egui::ProgressBar::new(volts / vmax));
        ui.label(format!("Lectura cruda: {} de {}", state.value, board::current().adc_max()));
        ui.label(format!("Aproximado, sobre una referencia de {vmax} V."));
        ui.colored_label(Color32::YELLOW, format!("Nunca mas de {vmax} V en el pin."));
    }

    fn pwm_controls(&mut self, ui: &mut egui::Ui, pin: u8) {
        ui.label("Frecuencia");
        let fixed = board::current().fixed_pwm_hz(pin);
        if let Some(hz) = fixed {
            self.pwm_freq = hz;
        }
        let slider = egui::Slider::new(&mut self.pwm_freq, 1..=board::current().pwm_max_hz())
            .logarithmic(true)
            .suffix(" Hz");
        let freq = ui.add_enabled(fixed.is_none(), slider);
        ui.label("Ciclo de trabajo");
        let duty = ui.add(
            egui::Slider::new(&mut self.pwm_duty, 0.0..=100.0)
                .fixed_decimals(1)
                .suffix(" %"),
        );
        let servo = ui
            .add_enabled(fixed.is_none(), egui::Button::new("Preajuste servo (50 Hz, centro)"))
            .clicked();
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
        // La senal de vida no se registra: llenaria la consola.
        if let (Some(cmd), Some(link)) = (self.control.alive(), &self.link) {
            let _ = link.tx.send(cmd.to_string());
        }
        // PARAR con el teclado desde cualquier pestana.
        let panic_key = ctx.input(|i| i.key_pressed(egui::Key::Escape) || i.key_pressed(egui::Key::Space));
        if self.control.is_remote() && panic_key {
            let stop = self.control.stop();
            self.send(stop);
        }
        let wait = if self.control.is_remote() {
            40
        } else if self.tests.is_running() {
            20
        } else {
            200
        };
        ctx.request_repaint_after(Duration::from_millis(wait));

        egui::TopBottomPanel::top("connection").show(ctx, |ui| {
            ui.horizontal(|ui| {
                let free = self.link.is_none() && !self.eraser.is_busy();
                ui.add_enabled_ui(free, |ui| {
                    egui::ComboBox::from_label("Puerto")
                        .selected_text(self.port.clone())
                        .show_ui(ui, |ui| {
                            for name in &self.ports {
                                ui.selectable_value(&mut self.port, name.clone(), name);
                            }
                        });
                });
                ui.add_enabled_ui(free, |ui| {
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
                } else if ui
                    .add_enabled(!self.port.is_empty() && !self.eraser.is_busy(), egui::Button::new("Conectar"))
                    .clicked()
                {
                    self.connect(ctx);
                }
                ui.label(match (&self.link, self.ready) {
                    (None, _) if self.ports.is_empty() => "No hay puertos: conecta la placa",
                    (None, _) => "Sin conexion",
                    (Some(_), false) => "Esperando al firmware...",
                    (Some(_), true) if self.observer => "Conectado (observando tu programa)",
                    (Some(_), true) => "Conectado",
                });
                ui.separator();
                let connected = self.link.is_some();
                self.eraser.button(ui, board::current(), &self.port, connected);
                if self.control.is_remote() {
                    let stop = egui::Button::new(RichText::new("PARAR").strong().color(Color32::WHITE))
                        .fill(Color32::from_rgb(190, 40, 40));
                    if ui.add(stop).clicked() {
                        let command = self.control.stop();
                        self.send(command);
                    }
                }
            });
        });

        self.eraser.window(ctx);

        egui::TopBottomPanel::bottom("console")
            .resizable(true)
            .default_height(130.0)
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
                ui.selectable_value(&mut self.tab, Tab::Library, "Libreria");
                ui.selectable_value(&mut self.tab, Tab::Control, "Control");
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
                    egui::ScrollArea::both().show(ui, |ui| {
                        if let Some(activity) = &self.espnow {
                            ui.label(activity.summary());
                            ui.separator();
                        }
                        self.program.ui(ui);
                    });
                    return;
                }
                Tab::Library => {
                    egui::ScrollArea::both().show(ui, |ui| self.library.ui(ui, board::current()));
                    return;
                }
                Tab::Control => {
                    let ready = self.ready;
                    let step = self.program.current.as_ref().map(|c| c.0.as_str());
                    let commands = egui::ScrollArea::both().show(ui, |ui| self.control.ui(ui, ready, step)).inner;
                    for command in commands {
                        self.send(command);
                    }
                    return;
                }
            }
            egui::ScrollArea::both().show(ui, |ui| {
                let board = board::current();
                ui.vertical_centered(|ui| ui.heading(board.name()));
                if let Some(pin) = board_view::show(ui, board, &self.pins, &self.names, self.selected, self.espnow.as_ref()) {
                    self.selected = Some(pin);
                    self.sync_pwm(pin);
                }
            });
        });
    }
}

fn main() -> eframe::Result {
    let db = db::Db::open("esp32-monitor.db").expect("no se pudo abrir la base de datos");
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1120.0, 820.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Monitor de pines",
        options,
        Box::new(|_cc| Ok(Box::new(App::new(db)))),
    )
}
