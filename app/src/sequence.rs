//! Secuencias de prueba y su ejecucion paso a paso. No depende de la interfaz.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::board::label;
use crate::PinState;

/// Plazo para que la placa confirme un comando.
const ACK_TIMEOUT: Duration = Duration::from_secs(2);
/// Plazo para que una comprobacion llegue a cumplirse.
const CHECK_TIMEOUT: Duration = Duration::from_millis(500);

#[derive(Clone, PartialEq, Serialize, Deserialize, Debug)]
#[serde(tag = "tipo", rename_all = "snake_case")]
pub enum Step {
    Mode { pin: u8, mode: String },
    Write { pin: u8, high: bool },
    Pwm { pin: u8, freq: u32, duty: f32 },
    Wait { ms: u32 },
    ExpectLevel { pin: u8, high: bool },
    ExpectVoltage { pin: u8, min: f32, max: f32 },
}

#[derive(Debug)]
pub struct StepResult {
    pub passed: bool,
    pub detail: String,
}

pub struct Runner {
    steps: Vec<Step>,
    /// Uno por cada paso terminado.
    pub results: Vec<StepResult>,
    started: Option<Instant>,
    acked: bool,
    stopped: bool,
}

fn level_name(high: bool) -> &'static str {
    if high {
        "HIGH"
    } else {
        "LOW"
    }
}

/// Ok si la condicion se cumple; Err explica lo que se ve.
fn check(step: &Step, pins: &BTreeMap<u8, PinState>) -> Result<String, String> {
    match *step {
        Step::ExpectLevel { pin, high } => match pins.get(&pin) {
            Some(s) if s.mode == "output" || s.mode.starts_with("input") => {
                let seen = s.value == 1;
                let text = format!("{} en {}", label(pin), level_name(seen));
                if seen == high {
                    Ok(text)
                } else {
                    Err(format!("{text}, se esperaba {}", level_name(high)))
                }
            }
            _ => Err(format!("{} no esta en entrada ni en salida", label(pin))),
        },
        Step::ExpectVoltage { pin, min, max } => match pins.get(&pin) {
            Some(s) if s.mode == "adc" => {
                let volts = s.mv as f32 / 1000.0;
                let text = format!("{} marca {volts:.2} V", label(pin));
                if (min..=max).contains(&volts) {
                    Ok(text)
                } else {
                    Err(format!("{text}, fuera de {min:.2} a {max:.2} V"))
                }
            }
            _ => Err(format!("{} no esta en modo analogico", label(pin))),
        },
        _ => Ok(String::new()),
    }
}

impl Runner {
    pub fn new(steps: Vec<Step>) -> Self {
        Self { steps, results: Vec::new(), started: None, acked: false, stopped: false }
    }

    /// None mientras sigue en marcha; luego, si paso todo.
    pub fn finished(&self) -> Option<bool> {
        let failed = self.results.iter().any(|r| !r.passed);
        if failed || self.stopped {
            Some(false)
        } else if self.results.len() == self.steps.len() {
            Some(true)
        } else {
            None
        }
    }

    /// Indice del paso en curso.
    pub fn current(&self) -> Option<usize> {
        self.finished().is_none().then_some(self.results.len())
    }

    /// Pines que la secuencia configura, para apagarlos al terminar.
    pub fn used_pins(&self) -> BTreeSet<u8> {
        self.steps
            .iter()
            .filter_map(|s| match s {
                Step::Mode { pin, .. } => Some(*pin),
                _ => None,
            })
            .collect()
    }

    fn done(&mut self, passed: bool, detail: impl Into<String>) {
        self.results.push(StepResult { passed, detail: detail.into() });
        self.started = None;
        self.acked = false;
    }

    pub fn stop(&mut self, reason: &str) {
        if self.finished().is_none() {
            self.done(false, reason);
            self.stopped = true;
        }
    }

    /// La placa informo de un pin.
    pub fn on_pin(&mut self, pin: u8, pins: &BTreeMap<u8, PinState>) {
        if self.started.is_none() {
            return;
        }
        let Some(step) = self.current().and_then(|i| self.steps.get(i)) else { return };
        self.acked |= match step {
            Step::Mode { pin: p, mode } => *p == pin && pins.get(&pin).is_some_and(|s| &s.mode == mode),
            Step::Write { pin: p, .. } | Step::Pwm { pin: p, .. } => *p == pin,
            _ => false,
        };
    }

    /// La placa rechazo el comando en curso.
    pub fn on_error(&mut self, message: &str) {
        if self.started.is_some() && self.finished().is_none() {
            self.done(false, format!("La placa dice: {message}"));
        }
    }

    /// Avanza la secuencia. Devuelve el comando que haya que enviar.
    pub fn tick(&mut self, now: Instant, pins: &BTreeMap<u8, PinState>) -> Option<Value> {
        let index = self.current()?;
        let step = self.steps.get(index)?.clone();
        let Some(started) = self.started else {
            self.started = Some(now);
            return match step {
                Step::Mode { pin, mode } => Some(json!({"cmd": "mode", "pin": pin, "mode": mode})),
                Step::Write { pin, high } => {
                    Some(json!({"cmd": "write", "pin": pin, "value": u8::from(high)}))
                }
                Step::Pwm { pin, freq, duty } => {
                    let duty = (f64::from(duty) * 10.0).round() / 10.0;
                    Some(json!({"cmd": "pwm", "pin": pin, "freq": freq, "duty": duty}))
                }
                _ => None,
            };
        };
        let elapsed = now.saturating_duration_since(started);
        match step {
            Step::Wait { ms } => {
                if elapsed >= Duration::from_millis(u64::from(ms)) {
                    self.done(true, format!("{ms} ms"));
                }
            }
            Step::ExpectLevel { .. } | Step::ExpectVoltage { .. } => match check(&step, pins) {
                Ok(detail) => self.done(true, detail),
                Err(detail) if elapsed >= CHECK_TIMEOUT => self.done(false, detail),
                Err(_) => {}
            },
            _ => {
                if self.acked {
                    self.done(true, "confirmado");
                } else if elapsed >= ACK_TIMEOUT {
                    self.done(false, "la placa no contesto");
                }
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pin(mode: &str, value: u16, mv: u32) -> PinState {
        PinState { mode: mode.into(), value, mv, freq: 0, duty: 0.0 }
    }

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn ejecuta_y_aprueba_una_secuencia() {
        let mut runner = Runner::new(vec![
            Step::Write { pin: 23, high: true },
            Step::Wait { ms: 100 },
            Step::ExpectLevel { pin: 22, high: true },
        ]);
        let mut pins = BTreeMap::from([(22, pin("input", 1, 0))]);
        let t = Instant::now();
        assert_eq!(runner.tick(t, &pins).unwrap()["cmd"], "write");
        pins.insert(23, pin("output", 1, 0));
        runner.on_pin(23, &pins);
        runner.tick(t, &pins);
        runner.tick(t, &pins);
        runner.tick(t + ms(50), &pins);
        assert_eq!(runner.finished(), None);
        runner.tick(t + ms(150), &pins);
        runner.tick(t + ms(150), &pins);
        runner.tick(t + ms(150), &pins);
        assert_eq!(runner.finished(), Some(true));
    }

    #[test]
    fn falla_si_la_condicion_no_se_cumple_a_tiempo() {
        let mut runner = Runner::new(vec![
            Step::ExpectVoltage { pin: 34, min: 3.0, max: 3.3 },
            Step::Wait { ms: 1 },
        ]);
        let pins = BTreeMap::from([(34, pin("adc", 0, 1_500))]);
        let t = Instant::now();
        runner.tick(t, &pins);
        runner.tick(t + ms(100), &pins);
        assert_eq!(runner.finished(), None);
        runner.tick(t + ms(600), &pins);
        assert_eq!(runner.finished(), Some(false));
        assert!(runner.results[0].detail.contains("1.50 V"));
        // Tras un fallo no se envia nada mas.
        assert!(runner.tick(t + ms(700), &pins).is_none());
    }

    #[test]
    fn falla_si_la_placa_no_confirma_o_rechaza() {
        let step = Step::Mode { pin: 23, mode: "output".into() };
        let pins = BTreeMap::new();
        let t = Instant::now();

        let mut silent = Runner::new(vec![step.clone()]);
        silent.tick(t, &pins);
        silent.tick(t + ms(2_500), &pins);
        assert_eq!(silent.finished(), Some(false));

        let mut rejected = Runner::new(vec![step]);
        rejected.tick(t, &pins);
        rejected.on_error("pin no permitido");
        assert_eq!(rejected.finished(), Some(false));
        assert_eq!(rejected.used_pins(), BTreeSet::from([23]));
    }

    #[test]
    fn los_pasos_se_guardan_y_se_leen() {
        let steps = vec![Step::Pwm { pin: 2, freq: 50, duty: 7.5 }];
        let text = serde_json::to_string(&steps).unwrap();
        assert_eq!(serde_json::from_str::<Vec<Step>>(&text).unwrap(), steps);
    }
}
