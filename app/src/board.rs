//! Distribucion de la ESP32 DevKit V1 de 30 pines (USB hacia abajo).

#[derive(Clone, Copy)]
pub enum Slot {
    Gpio(u8),
    /// Alimentacion, EN, etc.
    Fixed(&'static str),
}

use Slot::{Fixed, Gpio};

pub const LEFT: [Slot; 15] = [
    Fixed("EN"), Gpio(36), Gpio(39), Gpio(34), Gpio(35), Gpio(32), Gpio(33), Gpio(25),
    Gpio(26), Gpio(27), Gpio(14), Gpio(12), Gpio(13), Fixed("GND"), Fixed("VIN"),
];

pub const RIGHT: [Slot; 15] = [
    Gpio(23), Gpio(22), Gpio(1), Gpio(3), Gpio(21), Gpio(19), Gpio(18), Gpio(5),
    Gpio(17), Gpio(16), Gpio(4), Gpio(2), Gpio(15), Fixed("GND"), Fixed("3V3"),
];

/// Pines usados por la comunicacion USB.
pub fn is_reserved(pin: u8) -> bool {
    pin == 1 || pin == 3
}

pub fn is_input_only(pin: u8) -> bool {
    pin >= 34
}

pub fn is_strapping(pin: u8) -> bool {
    matches!(pin, 0 | 2 | 5 | 12 | 15)
}

/// Pines con convertidor analogico (ADC1: 32-39; ADC2: el resto, no usable con WiFi).
pub fn has_adc(pin: u8) -> bool {
    matches!(pin, 0 | 2 | 4 | 12..=15 | 25..=27 | 32..=36 | 39)
}
