//! Actividad ESP-NOW que informa tu programa.

use std::time::{Duration, Instant};

/// Cuanto permanece encendido un indicador tras un mensaje.
const FLASH: Duration = Duration::from_millis(300);

#[derive(Default)]
pub struct EspNow {
    pub tx: u32,
    pub fail: u32,
    pub rx: u32,
    pub tx_peer: String,
    pub rx_peer: String,
    pub rx_len: u32,
    tx_at: Option<Instant>,
    fail_at: Option<Instant>,
    rx_at: Option<Instant>,
}

fn recent(at: Option<Instant>) -> bool {
    at.is_some_and(|t| t.elapsed() < FLASH)
}

impl EspNow {
    /// Actualiza los contadores; los que suben encienden su indicador.
    pub fn update(&mut self, tx: u32, fail: u32, rx: u32) {
        let now = Some(Instant::now());
        if tx > self.tx {
            self.tx_at = now;
        }
        if fail > self.fail {
            self.fail_at = now;
        }
        if rx > self.rx {
            self.rx_at = now;
        }
        (self.tx, self.fail, self.rx) = (tx, fail, rx);
    }

    pub fn sending(&self) -> bool {
        recent(self.tx_at)
    }

    pub fn failing(&self) -> bool {
        recent(self.fail_at)
    }

    pub fn receiving(&self) -> bool {
        recent(self.rx_at)
    }

    pub fn summary(&self) -> String {
        let mut text = format!("ESP-NOW: {} enviados ({} fallidos), {} recibidos.", self.tx, self.fail, self.rx);
        if self.tx > 0 {
            text += &format!("\nUltimo envio a {}.", self.tx_peer);
        }
        if self.rx > 0 {
            text += &format!("\nUltimo recibido de {} ({} bytes).", self.rx_peer, self.rx_len);
        }
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn solo_se_enciende_lo_que_cambia() {
        let mut e = EspNow::default();
        e.update(1, 0, 0);
        assert!(e.sending() && !e.receiving() && !e.failing());
        e.update(1, 0, 3);
        assert!(e.receiving());
        assert_eq!((e.tx, e.rx), (1, 3));
    }
}
