//! Placas admitidas: distribucion de pines y lo que cada uno puede hacer.

use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Board {
    /// ESP32 DevKit V1 de 30 pines.
    Esp32,
    /// NodeMCU V3 (Lolin) con ESP8266.
    Esp8266,
}

#[derive(Clone, Copy)]
pub enum Slot {
    Gpio(u8),
    /// Alimentacion, EN, pines de la memoria, etc.
    Fixed(&'static str),
}

use Slot::{Fixed, Gpio};

/// Numero con el que el firmware del ESP8266 identifica la entrada A0.
pub const A0: u8 = 17;

/// Placa en uso. La usan las etiquetas de toda la interfaz.
static CURRENT: AtomicU8 = AtomicU8::new(0);

pub fn current() -> Board {
    match CURRENT.load(Ordering::Relaxed) {
        0 => Board::Esp32,
        _ => Board::Esp8266,
    }
}

pub fn set_current(board: Board) {
    CURRENT.store(board as u8, Ordering::Relaxed);
}

impl Board {
    pub const ALL: [Board; 2] = [Board::Esp32, Board::Esp8266];

    /// Segun el campo "board" del saludo; el firmware de ESP32 no lo envia.
    pub fn from_id(id: &str) -> Self {
        if id == "esp8266" {
            Board::Esp8266
        } else {
            Board::Esp32
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Board::Esp32 => "ESP32 DevKit V1",
            Board::Esp8266 => "NodeMCU V3 (ESP8266)",
        }
    }

    /// Columnas izquierda y derecha, con el USB hacia abajo.
    pub fn layout(self) -> ([Slot; 15], [Slot; 15]) {
        match self {
            Board::Esp32 => (
                [
                    Fixed("EN"), Gpio(36), Gpio(39), Gpio(34), Gpio(35), Gpio(32), Gpio(33), Gpio(25),
                    Gpio(26), Gpio(27), Gpio(14), Gpio(12), Gpio(13), Fixed("GND"), Fixed("VIN"),
                ],
                [
                    Gpio(23), Gpio(22), Gpio(1), Gpio(3), Gpio(21), Gpio(19), Gpio(18), Gpio(5),
                    Gpio(17), Gpio(16), Gpio(4), Gpio(2), Gpio(15), Fixed("GND"), Fixed("3V3"),
                ],
            ),
            Board::Esp8266 => (
                [
                    Gpio(A0), Fixed("RSV"), Fixed("RSV"), Fixed("SD3 (memoria)"), Fixed("SD2 (memoria)"),
                    Fixed("SD1 (memoria)"), Fixed("CMD (memoria)"), Fixed("SD0 (memoria)"),
                    Fixed("CLK (memoria)"), Fixed("GND"), Fixed("3V3"), Fixed("EN"), Fixed("RST"),
                    Fixed("GND"), Fixed("VIN"),
                ],
                [
                    Gpio(16), Gpio(5), Gpio(4), Gpio(0), Gpio(2), Fixed("3V3"), Fixed("GND"), Gpio(14),
                    Gpio(12), Gpio(13), Gpio(15), Gpio(3), Gpio(1), Fixed("GND"), Fixed("3V3"),
                ],
            ),
        }
    }

    /// Pines que se pueden usar, ordenados.
    pub fn usable_pins(self) -> Vec<u8> {
        let (left, right) = self.layout();
        let mut pins: Vec<u8> = left
            .iter()
            .chain(&right)
            .filter_map(|s| match s {
                Gpio(p) if !self.is_reserved(*p) => Some(*p),
                _ => None,
            })
            .collect();
        pins.sort_unstable();
        pins
    }

    pub fn label(self, pin: u8) -> String {
        if self == Board::Esp32 {
            return format!("GPIO {pin}");
        }
        let printed = match pin {
            16 => "D0",
            5 => "D1",
            4 => "D2",
            0 => "D3",
            2 => "D4",
            14 => "D5",
            12 => "D6",
            13 => "D7",
            15 => "D8",
            3 => "RX",
            1 => "TX",
            A0 => return "A0".to_string(),
            _ => return format!("GPIO {pin}"),
        };
        format!("{printed} (IO{pin})")
    }

    /// Pines usados por la comunicacion USB.
    pub fn is_reserved(self, pin: u8) -> bool {
        pin == 1 || pin == 3
    }

    pub fn supports(self, pin: u8, mode: &str) -> bool {
        match self {
            Board::Esp32 => match mode {
                "off" | "input" => true,
                // ADC1: 32-39; ADC2: el resto, no utilizable con WiFi.
                "adc" => matches!(pin, 0 | 2 | 4 | 12..=15 | 25..=27 | 32..=36 | 39),
                _ => pin < 34,
            },
            Board::Esp8266 => match (pin, mode) {
                (A0, _) => mode == "off" || mode == "adc",
                (_, "adc") => false,
                (_, "input_pulldown") => pin == 16,
                (_, "input_pullup") => pin != 16,
                _ => true,
            },
        }
    }

    pub fn can_capture(self, pin: u8) -> bool {
        // GPIO16 y A0 del ESP8266 no tienen interrupciones.
        self == Board::Esp32 || (pin != 16 && pin != A0)
    }

    /// Advertencia que conviene mostrar sobre este pin.
    pub fn warning(self, pin: u8) -> Option<&'static str> {
        match (self, pin) {
            (Board::Esp32, 0 | 2 | 5 | 12 | 15) => Some("Afecta el arranque: cuidado con lo que conectes."),
            (Board::Esp32, 34..) => Some("Solo entrada, sin pull interno."),
            (Board::Esp8266, 0) => Some("Debe estar en HIGH al arrancar (boton FLASH)."),
            (Board::Esp8266, 2) => Some("Debe estar en HIGH al arrancar. LED azul: se enciende con LOW."),
            (Board::Esp8266, 15) => Some("Debe estar en LOW al arrancar."),
            (Board::Esp8266, 16) => Some("Sin pull-up ni interrupciones. LED: se enciende con LOW."),
            (Board::Esp8266, A0) => Some("Unica entrada analogica."),
            _ => None,
        }
    }

    pub fn adc_max(self) -> u16 {
        match self {
            Board::Esp32 => 4095,
            Board::Esp8266 => 1023,
        }
    }

    pub fn pwm_max_hz(self) -> u32 {
        match self {
            Board::Esp32 => 40_000,
            Board::Esp8266 => 10_000,
        }
    }

    /// (salida, entrada, modo de la entrada) para la prueba de ejemplo con un cable.
    pub fn example(self) -> (u8, u8, &'static str) {
        match self {
            Board::Esp32 => (23, 22, "input_pulldown"),
            Board::Esp8266 => (5, 4, "input_pullup"),
        }
    }
}

/// Etiqueta del pin en la placa actual.
pub fn label(pin: u8) -> String {
    current().label(pin)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cada_placa_declara_lo_que_admite_cada_pin() {
        assert!(Board::Esp32.supports(34, "adc"));
        assert!(!Board::Esp32.supports(34, "output"));
        assert!(Board::Esp8266.supports(A0, "adc"));
        assert!(!Board::Esp8266.supports(A0, "input"));
        assert!(!Board::Esp8266.supports(16, "input_pullup"));
        assert!(Board::Esp8266.supports(16, "input_pulldown"));
        assert!(!Board::Esp8266.supports(5, "input_pulldown"));
        assert_eq!(Board::Esp8266.label(2), "D4 (IO2)");
        assert_eq!(Board::Esp8266.usable_pins(), vec![0, 2, 4, 5, 12, 13, 14, 15, 16, A0]);
        for board in Board::ALL {
            let (out, input, mode) = board.example();
            assert!(board.supports(out, "output") && board.supports(input, mode));
        }
    }
}
