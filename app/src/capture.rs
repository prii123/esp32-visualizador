//! Analisis de los flancos capturados. No depende de la interfaz.

pub struct Capture {
    pub pin: u8,
    /// (segundos desde el primer flanco, nivel a partir de ese instante)
    pub edges: Vec<(f64, bool)>,
}

#[derive(Default, Debug)]
pub struct Analysis {
    /// Duracion de cada ciclo completo, de subida a subida (s).
    pub periods: Vec<f64>,
    pub frequency: f64,
    pub duty_percent: f64,
    pub high: f64,
    pub min_period: f64,
    pub max_period: f64,
    /// Dos flancos seguidos en el mismo sentido: se perdio al menos uno.
    pub lost: usize,
}

impl Capture {
    pub fn new(pin: u8, resolution: u32, levels: &str, ticks: &[u32]) -> Self {
        let scale = 1.0 / f64::from(resolution.max(1));
        let edges = ticks
            .iter()
            .zip(levels.chars())
            .map(|(&t, level)| (f64::from(t) * scale, level == '1'))
            .collect();
        Self { pin, edges }
    }

    /// None si no hay ni un ciclo completo sin flancos perdidos.
    pub fn analyze(&self) -> Option<Analysis> {
        let mut result = Analysis {
            lost: self.edges.windows(2).filter(|w| w[0].1 == w[1].1).count(),
            ..Analysis::default()
        };
        let mut high_total = 0.0;
        // Un ciclo valido es subida, bajada, subida.
        for w in self.edges.windows(3) {
            if w[0].1 && !w[1].1 && w[2].1 {
                result.periods.push(w[2].0 - w[0].0);
                high_total += w[1].0 - w[0].0;
            }
        }
        if result.periods.is_empty() {
            return None;
        }
        let total: f64 = result.periods.iter().sum();
        let n = result.periods.len() as f64;
        result.frequency = n / total;
        result.duty_percent = 100.0 * high_total / total;
        result.high = high_total / n;
        result.min_period = result.periods.iter().copied().fold(f64::INFINITY, f64::min);
        result.max_period = result.periods.iter().copied().fold(0.0, f64::max);
        Some(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn mide_frecuencia_y_ciclo() {
        // 1 kHz al 25 % con un reloj de 1 MHz, empezando en una bajada.
        let c = Capture::new(2, 1_000_000, "01010", &[0, 750, 1000, 1750, 2000]);
        let a = c.analyze().unwrap();
        assert_eq!(a.periods.len(), 1);
        assert!(close(a.frequency, 1000.0));
        assert!(close(a.duty_percent, 25.0));
        assert!(close(a.high, 0.000_25));
        assert_eq!(a.lost, 0);
    }

    #[test]
    fn avisa_de_flancos_perdidos() {
        let c = Capture::new(2, 1_000_000, "11010", &[0, 100, 200, 300, 400]);
        let a = c.analyze().unwrap();
        assert_eq!(a.lost, 1);
        assert_eq!(a.periods.len(), 1);
    }

    #[test]
    fn sin_ciclos_completos_no_hay_medida() {
        assert!(Capture::new(2, 1_000_000, "10", &[0, 100]).analyze().is_none());
        assert!(Capture::new(2, 1_000_000, "", &[]).analyze().is_none());
    }
}
