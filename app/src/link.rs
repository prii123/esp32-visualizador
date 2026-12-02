//! Comunicacion serie en un hilo aparte para no bloquear la interfaz.

use std::io::{ErrorKind, Read, Write};
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::thread;
use std::time::Duration;

use eframe::egui;
use serde::Deserialize;

use crate::program::Task;

/// Mensajes que envia el firmware.
#[derive(Deserialize)]
#[serde(tag = "evt", rename_all = "lowercase")]
pub enum Event {
    Hello {
        ver: u32,
        /// "test" u "observer".
        #[serde(default)]
        mode: String,
        /// "esp8266"; vacio en la ESP32.
        #[serde(default)]
        board: String,
    },
    Watch { pin: u8, name: String },
    Step { name: String, us: u64 },
    Sys { uptime: u64, heap: u32, min_heap: u32, reset: String, tasks: Vec<Task> },
    Pin {
        pin: u8,
        mode: String,
        value: u16,
        #[serde(default)]
        mv: u32,
        #[serde(default)]
        freq: u32,
        #[serde(default)]
        duty: f32,
        /// Milisegundos desde que arranco la placa.
        #[serde(default)]
        t: i64,
    },
    Espnow {
        tx: u32,
        fail: u32,
        rx: u32,
        tx_peer: String,
        rx_peer: String,
        rx_len: u32,
    },
    /// Mando declarado por tu programa.
    Control { name: String, min: i32, max: i32, value: i32 },
    Value { name: String, value: f32 },
    Remote { on: bool },
    Capture {
        pin: u8,
        /// Ticks por segundo del reloj de captura.
        res: u32,
        levels: String,
        edges: Vec<u32>,
    },
    Error { msg: String },
}

pub enum Incoming {
    Line(String),
    Closed(String),
}

/// Al soltar el Link se cierra el canal y el hilo termina.
pub struct Link {
    pub tx: Sender<String>,
    pub rx: Receiver<Incoming>,
}

pub fn connect(port_name: &str, baud: u32, ctx: egui::Context) -> serialport::Result<Link> {
    let mut port = serialport::new(port_name, baud)
        .timeout(Duration::from_millis(20))
        .open()?;
    // Evita dejar la DevKit en reset o en modo de carga.
    let _ = port.write_data_terminal_ready(false);
    let _ = port.write_request_to_send(false);

    let (tx, commands) = channel::<String>();
    let (events, rx) = channel::<Incoming>();

    thread::spawn(move || {
        let mut pending: Vec<u8> = Vec::new();
        let mut chunk = [0u8; 256];
        let reason = 'io: loop {
            loop {
                match commands.try_recv() {
                    Ok(cmd) => {
                        if let Err(e) = port.write_all(format!("{cmd}\n").as_bytes()) {
                            break 'io e.to_string();
                        }
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => return,
                }
            }

            match port.read(&mut chunk) {
                Ok(n) => pending.extend_from_slice(&chunk[..n]),
                Err(e) if e.kind() == ErrorKind::TimedOut => {}
                Err(e) => break e.to_string(),
            }

            while let Some(end) = pending.iter().position(|&b| b == b'\n') {
                let bytes: Vec<u8> = pending.drain(..=end).collect();
                let mut line = String::from_utf8_lossy(&bytes).trim().to_string();
                // Un printf sin salto de linea queda pegado delante del mensaje.
                if let Some(start) = line.find("{\"evt\"").filter(|&i| i > 0) {
                    let message = line.split_off(start);
                    if events.send(Incoming::Line(line)).is_err() {
                        return;
                    }
                    line = message;
                }
                if !line.is_empty() {
                    if events.send(Incoming::Line(line)).is_err() {
                        return;
                    }
                    ctx.request_repaint();
                }
            }
            // Basura sin salto de linea (p. ej. otra velocidad): se descarta.
            if pending.len() > 8192 {
                pending.clear();
            }
        };
        let _ = events.send(Incoming::Closed(reason));
        ctx.request_repaint();
    });

    Ok(Link { tx, rx })
}
