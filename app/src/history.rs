//! Historial de senales para la linea de tiempo. No depende de la interfaz.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::time::Instant;

/// Muestras que se conservan por pin; las mas antiguas se descartan.
const MAX_SAMPLES: usize = 20_000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Digital,
    Analog,
}

#[derive(Clone, Copy, Debug)]
pub struct Sample {
    /// Segundos desde la primera muestra.
    pub t: f64,
    /// None: el pin deja de registrarse (apagado, PWM o desconexion).
    pub value: Option<(Kind, f64)>,
}

#[derive(Default)]
pub struct History {
    pub pins: BTreeMap<u8, Vec<Sample>>,
    /// Reloj de la placa (ms) que corresponde a t = 0.
    origin_ms: Option<i64>,
    last_ms: i64,
    last_t: f64,
    last_seen: Option<Instant>,
}

impl History {
    /// Agrega un aviso de la placa. `mv` solo se usa en modo ADC.
    pub fn push(&mut self, ms: i64, pin: u8, mode: &str, value: u16, mv: u32) {
        match self.origin_ms {
            None => self.origin_ms = Some(ms),
            // El reloj retrocedio: la placa se reinicio. Se continua un segundo despues.
            Some(_) if ms < self.last_ms => {
                let restart = self.last_t + 1.0;
                self.close_all(self.last_t);
                self.origin_ms = Some(ms - (restart * 1000.0) as i64);
            }
            Some(_) => {}
        }
        self.last_ms = ms;
        self.last_t = (ms - self.origin_ms.unwrap_or(ms)) as f64 / 1000.0;
        self.last_seen = Some(Instant::now());

        let value = match mode {
            "input" | "input_pullup" | "input_pulldown" | "output" => {
                Some((Kind::Digital, f64::from(value.min(1))))
            }
            "adc" => Some((Kind::Analog, f64::from(mv) / 1000.0)),
            _ => None,
        };
        // Un pin que nunca se registro no necesita marcar su apagado.
        if value.is_none() && !self.pins.contains_key(&pin) {
            return;
        }
        let samples = self.pins.entry(pin).or_default();
        samples.push(Sample { t: self.last_t, value });
        if samples.len() > MAX_SAMPLES {
            samples.drain(..MAX_SAMPLES / 10);
        }
    }

    /// Hora actual estimada en la escala del historial.
    pub fn now(&self) -> f64 {
        self.last_t + self.last_seen.map_or(0.0, |i| i.elapsed().as_secs_f64())
    }

    /// Congela el reloj en la ultima muestra (sesiones guardadas).
    pub fn stop_at_last(&mut self) {
        self.last_seen = None;
    }

    /// Corta las senales activas (desconexion).
    pub fn stop(&mut self) {
        let now = self.now();
        self.close_all(now);
        self.last_t = now;
        self.last_seen = None;
    }

    fn close_all(&mut self, t: f64) {
        for samples in self.pins.values_mut() {
            if samples.last().is_some_and(|s| s.value.is_some()) {
                samples.push(Sample { t, value: None });
            }
        }
    }

    pub fn has(&self, pin: u8, kind: Kind) -> bool {
        self.pins
            .get(&pin)
            .is_some_and(|s| s.iter().any(|s| matches!(s.value, Some((k, _)) if k == kind)))
    }

    /// Trazos en escalera de un pin hasta `end`: cada valor se mantiene hasta el siguiente.
    pub fn steps(&self, pin: u8, kind: Kind, end: f64) -> Vec<Vec<[f64; 2]>> {
        let mut segments = Vec::new();
        let mut current: Vec<[f64; 2]> = Vec::new();
        let samples = self.pins.get(&pin).map(Vec::as_slice).unwrap_or_default();
        for sample in samples.iter().take_while(|s| s.t <= end) {
            // El valor anterior llega hasta este instante.
            if let Some(&[_, previous]) = current.last() {
                current.push([sample.t, previous]);
            }
            match sample.value {
                Some((k, v)) if k == kind => current.push([sample.t, v]),
                _ if !current.is_empty() => segments.push(std::mem::take(&mut current)),
                _ => {}
            }
        }
        if let Some(&[_, value]) = current.last() {
            current.push([end, value]);
            segments.push(current);
        }
        segments
    }

    pub fn to_csv(&self) -> String {
        let mut rows: Vec<(f64, u8, Sample)> = self
            .pins
            .iter()
            .flat_map(|(&pin, samples)| samples.iter().map(move |&s| (s.t, pin, s)))
            .collect();
        rows.sort_by(|a, b| a.0.total_cmp(&b.0));

        let mut csv = String::from("t_s,pin,tipo,valor\n");
        for (t, pin, sample) in rows {
            let _ = match sample.value {
                Some((Kind::Digital, v)) => writeln!(csv, "{t:.3},{pin},digital,{v:.0}"),
                Some((Kind::Analog, v)) => writeln!(csv, "{t:.3},{pin},voltios,{v:.3}"),
                None => writeln!(csv, "{t:.3},{pin},fin,"),
            };
        }
        csv
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dibuja_escalones_hasta_el_final() {
        let mut h = History::default();
        h.push(5_000, 22, "input", 0, 0);
        h.push(7_000, 22, "input", 1, 0);
        assert_eq!(
            h.steps(22, Kind::Digital, 3.0),
            vec![vec![[0.0, 0.0], [2.0, 0.0], [2.0, 1.0], [3.0, 1.0]]]
        );
    }

    #[test]
    fn apagar_un_pin_corta_el_trazo() {
        let mut h = History::default();
        h.push(0, 2, "output", 1, 0);
        h.push(1_000, 2, "off", 0, 0);
        h.push(2_000, 2, "output", 0, 0);
        let steps = h.steps(2, Kind::Digital, 3.0);
        assert_eq!(steps.len(), 2);
        assert_eq!(steps[0], vec![[0.0, 1.0], [1.0, 1.0]]);
    }

    #[test]
    fn un_reinicio_de_la_placa_no_retrocede_el_tiempo() {
        let mut h = History::default();
        h.push(60_000, 34, "adc", 0, 1_000);
        h.push(62_000, 34, "adc", 0, 2_000);
        h.push(500, 34, "adc", 0, 500);
        let times: Vec<f64> = h.pins[&34].iter().map(|s| s.t).collect();
        assert_eq!(times, vec![0.0, 2.0, 2.0, 3.0]);
        assert_eq!(h.steps(34, Kind::Analog, 4.0).len(), 2);
    }

    #[test]
    fn exporta_csv_ordenado() {
        let mut h = History::default();
        h.push(0, 34, "adc", 100, 1_650);
        h.push(250, 2, "output", 1, 0);
        h.push(500, 5, "pwm", 0, 0);
        assert_eq!(h.to_csv(), "t_s,pin,tipo,valor\n0.000,34,voltios,1.650\n0.250,2,digital,1\n");
    }
}
