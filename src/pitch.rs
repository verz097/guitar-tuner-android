//! Определение высоты тона методом Мак-Леода (нормализованная квадратичная
//! разность) — тот же алгоритм, что в настольном тюнере, но для живого сигнала
//! микрофона: маленькое окно и поиск только вокруг выбранной струны.

/// Ниже этого среднеквадратичного уровня считаем, что струна не звучит.
const MIN_RMS: f64 = 0.003;

/// Переиспользуемые буферы детектора: в приложении он вызывается десятки раз
/// в секунду, поэтому ни сигнал, ни NSDF не должны аллоцироваться заново.
pub struct Detector {
    /// Сигнал без постоянной составляющей, прореженный вдвое.
    x: Vec<f32>,
    /// Префиксные суммы квадратов `x` — энергия окна для каждого сдвига.
    energy: Vec<f32>,
    /// Значения NSDF по задержкам.
    nsdf: Vec<f64>,
}

impl Default for Detector {
    fn default() -> Self {
        Self::new()
    }
}

impl Detector {
    pub fn new() -> Self {
        Self {
            x: Vec::with_capacity(2_048),
            energy: Vec::with_capacity(2_049),
            nsdf: Vec::with_capacity(1_024),
        }
    }

    /// Частота и «ясность» (0..1) в окне `samples` при частоте дискретизации `sr`.
    ///
    /// Ищет только в диапазоне `min_freq..=max_freq`, поэтому не прыгает на октаву
    /// и не цепляет соседние струны.
    pub fn detect(
        &mut self,
        samples: &[f32],
        sr: u32,
        min_freq: f64,
        max_freq: f64,
    ) -> Option<(f64, f64)> {
        if samples.len() < 512 || sr == 0 || !(min_freq > 0.0) || !(max_freq > min_freq) {
            return None;
        }

        // Прореживаем вдвое: для гитары выше 500 Гц делать нечего, а работы
        // становится вчетверо меньше. Соседние сэмплы усредняются, так что
        // высокие частоты не заворачиваются вниз.
        self.x.clear();
        self.x.reserve(samples.len() / 2);
        let mut sum = 0.0f64;
        let mut sum_sq = 0.0f64;
        for pair in samples.chunks_exact(2) {
            let value = 0.5 * (pair[0] + pair[1]);
            self.x.push(value);
            sum += value as f64;
            sum_sq += (value as f64) * (value as f64);
        }
        let len = self.x.len();
        if len < 256 {
            return None;
        }

        let rms = (sum_sq / len as f64).sqrt();
        if rms < MIN_RMS {
            return None;
        }

        let mean = (sum / len as f64) as f32;
        for value in &mut self.x {
            *value -= mean;
        }

        // Префиксные суммы квадратов: энергия окна для каждого сдвига
        // считается вычитанием, а не вторым проходом по сэмплам.
        self.energy.clear();
        self.energy.reserve(len + 1);
        self.energy.push(0.0);
        let mut acc = 0.0f32;
        for &value in &self.x {
            acc += value * value;
            self.energy.push(acc);
        }

        let dsr = sr as f64 * 0.5;
        let min_lag = (dsr / max_freq).floor().max(2.0) as usize;
        let max_lag = ((dsr / min_freq).ceil() as usize).min(len / 2);
        if max_lag <= min_lag + 2 {
            return None;
        }

        self.nsdf.clear();
        self.nsdf.resize(max_lag + 2, 0.0);

        // Считаем только задержки, нужные для поиска: от min_lag−1 до
        // max_lag+1. В ручном режиме это в разы меньше полного диапазона.
        let first = min_lag.saturating_sub(1);
        let last = max_lag + 1;
        let x = &self.x;
        let energy = &self.energy;
        for lag in first..=last {
            let m = len - lag;
            if m == 0 {
                continue;
            }
            let head = &x[..m];
            let tail = &x[lag..lag + m];
            let mut ac = 0.0f32;
            for i in 0..m {
                ac += head[i] * tail[i];
            }
            let window_energy = energy[m] + energy[len] - energy[lag];
            self.nsdf[lag] = if window_energy > 0.0 {
                (2.0 * ac / window_energy) as f64
            } else {
                0.0
            };
        }

        // Первый достаточно высокий локальный максимум даёт основной тон, а не
        // гармонику: у гармоник пик ниже и приходит раньше по времени.
        let mut best = 0.0f64;
        for tau in min_lag..=max_lag {
            best = best.max(self.nsdf[tau]);
        }
        if best <= 0.0 {
            return None;
        }
        let threshold = 0.85 * best;

        let mut found = None;
        for tau in (min_lag + 1)..max_lag {
            if self.nsdf[tau] > self.nsdf[tau - 1]
                && self.nsdf[tau] >= self.nsdf[tau + 1]
                && self.nsdf[tau] >= threshold
            {
                found = Some(tau);
                break;
            }
        }
        // Если пик пришёлся на край диапазона, берём просто лучший сдвиг.
        let tau = found.unwrap_or_else(|| {
            let mut best_tau = min_lag;
            for t in min_lag..=max_lag {
                if self.nsdf[t] > self.nsdf[best_tau] {
                    best_tau = t;
                }
            }
            best_tau
        });

        let (a, b, c) = (self.nsdf[tau - 1], self.nsdf[tau], self.nsdf[tau + 1]);
        let denom = a - 2.0 * b + c;
        let delta = if denom.abs() > 1e-12 {
            (0.5 * (a - c) / denom).clamp(-1.0, 1.0)
        } else {
            0.0
        };
        let refined = tau as f64 + delta;
        if refined <= 1.0 {
            return None;
        }

        let freq = dsr / refined;
        if !(min_freq..=max_freq).contains(&freq) {
            return None;
        }
        Some((freq, b.clamp(0.0, 1.0)))
    }
}

/// Одноразовый вариант детектора для тестов и синтезированных нот.
pub fn detect_near(samples: &[f32], sr: u32, min_freq: f64, max_freq: f64) -> Option<(f64, f64)> {
    Detector::new().detect(samples, sr, min_freq, max_freq)
}

/// Синтезированная струна для тестов и эталонного тона.
pub fn sine(freq: f64, sr: u32, seconds: f64) -> Vec<f32> {
    let n = (seconds * sr as f64) as usize;
    (0..n)
        .map(|i| (std::f64::consts::TAU * freq * i as f64 / sr as f64).sin() as f32 * 0.5)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_a_sine() {
        let sr = 48_000;
        let samples = sine(110.0, sr, 0.2);
        let (f, clarity) = detect_near(&samples, sr, 70.0, 140.0).expect("pitch");
        assert!((f - 110.0).abs() < 0.5, "got {f}");
        assert!(clarity > 0.8);
    }

    #[test]
    fn finds_low_string() {
        let sr = 48_000;
        let samples = sine(82.41, sr, 0.25);
        let (f, _) = detect_near(&samples, sr, 82.41 * 0.72, 82.41 * 1.4).expect("pitch");
        assert!((f - 82.41).abs() < 0.4, "got {f}");
    }

    #[test]
    fn finds_every_standard_string() {
        let sr = 48_000;
        for freq in [82.41, 110.0, 146.83, 196.0, 246.94, 329.63] {
            let samples = sine(freq, sr, 0.25);
            let (f, clarity) =
                detect_near(&samples, sr, freq * 0.72, freq * 1.4).expect("pitch");
            assert!((f - freq).abs() < 0.4, "{freq}: got {f}");
            assert!(clarity > 0.7, "{freq}: clarity {clarity}");
        }
    }

    #[test]
    fn silence_has_no_pitch() {
        let samples = vec![0.0f32; 4096];
        assert!(detect_near(&samples, 48_000, 70.0, 140.0).is_none());
    }

    #[test]
    fn detector_can_be_reused() {
        let sr = 48_000;
        let mut detector = Detector::new();
        let first = sine(110.0, sr, 0.2);
        let second = sine(196.0, sr, 0.2);
        for _ in 0..3 {
            let (f, _) = detector.detect(&first, sr, 70.0, 140.0).expect("first");
            assert!((f - 110.0).abs() < 0.5, "got {f}");
            let (f, _) = detector.detect(&second, sr, 130.0, 260.0).expect("second");
            assert!((f - 196.0).abs() < 0.5, "got {f}");
        }
    }
}
