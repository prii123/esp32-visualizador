//! Pestana "Libreria": entrega el ZIP de la placa elegida y explica como usarlo.

use std::path::Path;

use eframe::egui::{self, RichText};

use crate::board::Board;

struct Library {
    file: &'static str,
    zip: &'static [u8],
    target: &'static str,
    steps: &'static str,
    example: &'static str,
}

/// Los ZIP van dentro del ejecutable; se crean con generar-librerias.ps1.
fn library(board: Board) -> Option<Library> {
    match board {
        Board::Esp32 => Some(Library {
            file: "pinmon-esp32.zip",
            zip: include_bytes!("../../librerias/zip/pinmon-esp32.zip"),
            target: "ESP32 con PlatformIO y ESP-IDF",
            steps: include_str!("../../librerias/LEEME-esp32.txt"),
            example: "#include \"pinmon.h\"\n\nvoid app_main(void)\n{\n    // configura tus pines como siempre\n    ESP_ERROR_CHECK(pinmon_start_observer());\n    pinmon_watch(23, \"bomba\");\n\n    while (1) {\n        pinmon_step(\"mi paso\");\n        vTaskDelay(pdMS_TO_TICKS(200));\n    }\n}\n",
        }),
        Board::Esp8266 => Some(Library {
            file: "pinmon-esp8266.zip",
            zip: include_bytes!("../../librerias/zip/pinmon-esp8266.zip"),
            target: "ESP8266 con PlatformIO y Arduino",
            steps: include_str!("../../librerias/esp8266/LEEME-pinmon.txt"),
            example: "#include <Arduino.h>\n#include \"pinmon.h\"\n\nvoid setup() {\n  pinMode(D1, OUTPUT);\n  pinmon_start_observer();\n  pinmon_watch(D1, \"bomba\");\n}\n\nvoid loop() {\n  pinmon_step(\"mi paso\");\n  delay(200);\n}\n",
        }),
        Board::Nano | Board::Atmega328 => None,
    }
}

/// Escribe el ZIP en la carpeta `librerias_zip` junto a la app y devuelve su ruta.
fn save(lib: &Library) -> std::io::Result<std::path::PathBuf> {
    let folder = std::env::current_dir()?.join("librerias_zip");
    std::fs::create_dir_all(&folder)?;
    let path = folder.join(lib.file);
    std::fs::write(&path, lib.zip)?;
    Ok(path)
}

fn open_folder(path: &Path) -> std::io::Result<()> {
    // El explorador deja el archivo seleccionado.
    std::process::Command::new("explorer").arg("/select,").arg(path).spawn()?;
    Ok(())
}

#[derive(Default)]
pub struct LibraryTab {
    /// (archivo, mensaje) de la ultima accion.
    status: Option<(&'static str, String)>,
}

impl LibraryTab {
    pub fn ui(&mut self, ui: &mut egui::Ui, board: Board) {
        let Some(lib) = library(board) else {
            ui.heading(board.name());
            ui.label("Todavia no hay libreria de observacion para esta placa.");
            return;
        };
        ui.heading(format!("Libreria para {}", board.name()));
        ui.label(lib.target);
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if ui.button(RichText::new(format!("Guardar {}", lib.file)).strong()).clicked() {
                let message = match save(&lib) {
                    Ok(path) => match open_folder(&path) {
                        Ok(()) => format!("Guardado en {}", path.display()),
                        Err(e) => format!("Guardado en {} (no se pudo abrir: {e})", path.display()),
                    },
                    Err(e) => format!("No se pudo guardar: {e}"),
                };
                self.status = Some((lib.file, message));
            }
            if ui.button("Copiar ejemplo").clicked() {
                ui.output_mut(|o| o.copied_text = lib.example.to_string());
                self.status = Some((lib.file, "Ejemplo copiado.".into()));
            }
        });
        if let Some((file, message)) = &self.status {
            if *file == lib.file {
                ui.label(message);
            }
        }
        ui.separator();
        ui.label(RichText::new(lib.steps).monospace());
        ui.separator();
        ui.label("Ejemplo minimo:");
        ui.label(RichText::new(lib.example).monospace());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cada_zip_es_valido_y_corresponde_a_su_placa() {
        for (board, entry) in [(Board::Esp32, "components/pinmon/pinmon.c"), (Board::Esp8266, "lib/pinmon/src/pinmon.cpp")] {
            let zip = library(board).unwrap().zip;
            assert_eq!(&zip[..4], b"PK\x03\x04");
            assert!(zip.windows(entry.len()).any(|w| w == entry.as_bytes()), "{entry}");
        }
        assert!(library(Board::Nano).is_none());
    }
}
