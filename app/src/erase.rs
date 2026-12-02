//! Borrado completo de la memoria flash de una ESP con esptool (de PlatformIO).

use std::path::PathBuf;
use std::process::Command;
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::thread;

use eframe::egui::{self, Color32, RichText};

use crate::board::Board;

/// Nombre del chip para esptool; None si la placa no se borra de esta forma.
fn chip(board: Board) -> Option<&'static str> {
    match board {
        Board::Esp32 => Some("esp32"),
        Board::Esp8266 => Some("esp8266"),
        Board::Nano | Board::Atmega328 => None,
    }
}

/// Con `--chip`, esptool se niega a continuar si hay otro chip conectado.
fn arguments(chip: &str, port: &str, action: &str) -> Vec<String> {
    ["--chip", chip, "--port", port, action].map(String::from).to_vec()
}

fn find_mac(output: &str) -> Option<String> {
    output
        .lines()
        .find_map(|l| l.trim().strip_prefix("MAC:"))
        .map(|m| m.trim().to_uppercase())
}

/// La linea que mejor explica un fallo de esptool.
fn reason(output: &str) -> String {
    let lines = || output.lines().map(str::trim).filter(|l| !l.is_empty());
    lines()
        .find(|l| l.contains("error") || l.contains("Error"))
        .or_else(|| lines().last())
        .unwrap_or("sin respuesta")
        .to_string()
}

fn platformio_file(parts: &[&str]) -> Option<PathBuf> {
    let mut path = PathBuf::from(std::env::var_os("USERPROFILE")?);
    path.push(".platformio");
    path.extend(parts);
    path.exists().then_some(path)
}

/// Ejecuta esptool. Ok con su salida; Err con el motivo.
fn esptool(args: &[String]) -> Result<String, String> {
    let python = platformio_file(&["penv", "Scripts", "python.exe"]);
    let script = platformio_file(&["packages", "tool-esptoolpy", "esptool.py"]);
    let (Some(python), Some(script)) = (python, script) else {
        return Err("no se encontro esptool: hace falta PlatformIO instalado".into());
    };
    let mut command = Command::new(python);
    command.arg(script).args(args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // Sin ventana de consola.
        command.creation_flags(0x0800_0000);
    }
    let output = command.output().map_err(|e| e.to_string())?;
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&output.stderr));
    if output.status.success() {
        Ok(text)
    } else {
        Err(reason(&text))
    }
}

type Job = Receiver<Result<String, String>>;

fn start(args: Vec<String>, ctx: egui::Context) -> Job {
    let (tx, rx) = channel();
    thread::spawn(move || {
        let _ = tx.send(esptool(&args));
        ctx.request_repaint();
    });
    rx
}

#[derive(Default)]
enum Stage {
    #[default]
    Idle,
    /// Leyendo la MAC para confirmar que placa es.
    Checking(Job),
    Confirm {
        mac: String,
    },
    Erasing(Job),
    Done {
        ok: bool,
        message: String,
    },
}

#[derive(Default)]
pub struct Eraser {
    stage: Stage,
    port: String,
    chip: &'static str,
    board_name: &'static str,
}

impl Eraser {
    /// Mientras sea true no se debe abrir el puerto ni cambiar de placa.
    pub fn is_busy(&self) -> bool {
        !matches!(self.stage, Stage::Idle)
    }

    /// Boton de la barra superior.
    pub fn button(&mut self, ui: &mut egui::Ui, board: Board, port: &str, connected: bool) {
        let enabled = chip(board).is_some() && !port.is_empty() && !connected && !self.is_busy();
        let response = ui
            .add_enabled(enabled, egui::Button::new("Borrar placa..."))
            .on_disabled_hover_text(if chip(board).is_none() {
                "Solo para ESP32 y ESP8266."
            } else {
                "Desconecta y elige un puerto."
            });
        if let (true, Some(chip)) = (response.clicked(), chip(board)) {
            self.port = port.to_string();
            self.chip = chip;
            self.board_name = board.name();
            let args = arguments(chip, port, "read_mac");
            self.stage = Stage::Checking(start(args, ui.ctx().clone()));
        }
    }

    fn advance(&mut self) {
        let result = match &self.stage {
            Stage::Checking(job) | Stage::Erasing(job) => match job.try_recv() {
                Ok(result) => result,
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => Err("el proceso se interrumpio".into()),
            },
            _ => return,
        };
        let checking = matches!(self.stage, Stage::Checking(_));
        self.stage = match result {
            Ok(output) if checking => Stage::Confirm {
                mac: find_mac(&output).unwrap_or_else(|| "desconocida".into()),
            },
            Ok(_) => Stage::Done {
                ok: true,
                message: "La placa quedo vacia. Para volver a usarla, cargale un programa.".into(),
            },
            Err(message) => Stage::Done { ok: false, message },
        };
    }

    /// Ventana de confirmacion, progreso y resultado.
    pub fn window(&mut self, ctx: &egui::Context) {
        self.advance();
        if !self.is_busy() {
            return;
        }
        let mut next = None;
        egui::Window::new("Borrar placa")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .show(ctx, |ui| {
                ui.set_width(380.0);
                match &self.stage {
                    Stage::Idle => {}
                    Stage::Checking(_) => {
                        ui.label(format!("Identificando la placa en {}...", self.port));
                        ui.spinner();
                    }
                    Stage::Confirm { mac } => {
                        ui.label(RichText::new(format!("{} en {}", self.board_name, self.port)).strong());
                        ui.label(format!("MAC: {mac}"));
                        ui.add_space(6.0);
                        ui.colored_label(
                            Color32::YELLOW,
                            "Se borrara TODA la memoria flash: el programa y los datos guardados \
                             en la placa. No se puede deshacer.",
                        );
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            if ui.button("Cancelar").clicked() {
                                next = Some(Stage::Idle);
                            }
                            let erase = RichText::new("Si, borrar todo").color(Color32::from_rgb(255, 110, 100));
                            if ui.button(erase).clicked() {
                                let args = arguments(self.chip, &self.port, "erase_flash");
                                next = Some(Stage::Erasing(start(args, ctx.clone())));
                            }
                        });
                    }
                    Stage::Erasing(_) => {
                        ui.label("Borrando... no desconectes el cable ni cierres la app.");
                        ui.spinner();
                    }
                    Stage::Done { ok, message } => {
                        let color = if *ok { Color32::from_rgb(80, 200, 120) } else { Color32::from_rgb(235, 100, 90) };
                        let title = if *ok { "Borrado completo" } else { "No se pudo completar" };
                        ui.colored_label(color, RichText::new(title).strong());
                        ui.label(message);
                        if ui.button("Cerrar").clicked() {
                            next = Some(Stage::Idle);
                        }
                    }
                }
            });
        if let Some(stage) = next {
            self.stage = stage;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn solo_las_esp_se_borran_con_esptool() {
        assert_eq!(chip(Board::Esp32), Some("esp32"));
        assert_eq!(chip(Board::Esp8266), Some("esp8266"));
        assert!(chip(Board::Nano).is_none() && chip(Board::Atmega328).is_none());
        assert_eq!(
            arguments("esp8266", "COM7", "erase_flash"),
            ["--chip", "esp8266", "--port", "COM7", "erase_flash"]
        );
    }

    #[test]
    fn interpreta_la_salida_de_esptool() {
        let output = "Chip is ESP8266EX\nMAC: 40:91:51:4c:15:de\nHard resetting...";
        assert_eq!(find_mac(output).as_deref(), Some("40:91:51:4C:15:DE"));
        let failure = "Connecting...\n\nA fatal error occurred: This chip is ESP8266 not ESP32.\n";
        assert_eq!(reason(failure), "A fatal error occurred: This chip is ESP8266 not ESP32.");
    }
}
