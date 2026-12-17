//! Синтез эталонных тонов: щипок струны с гармониками, спадом и мягкой атакой.
//! Ноты считаются в том же месте, где живёт микрофонный детектор, поэтому
//! тюнер можно проверить сам на себе.

pub const TONE_SECONDS: f64 = 2.4;
pub const ARPEGGIO_NOTE_SECONDS: f64 = 1.8;
pub const ARPEGGIO_GAP_SECONDS: f64 = 0.12;

/// Максимум гармоник на ноту. Массив фиксированного размера избавляет
/// синтез от аллокаций и лишних проверок.
const MAX_HARMONICS: usize = 16;

/// Одна нота, нормализованная по пику.
pub fn synthesize(freq: f64, seconds: f64, sample_rate: u32) -> Vec<f32> {
    let freq = freq.clamp(20.0, 4000.0);
    let sr = sample_rate as f64;
    let n = ((seconds * sr) as usize).max(1);
    let nyquist = sr / 2.0;
    let harmonics = ((nyquist / freq).floor() as usize).clamp(1, MAX_HARMONICS);
    let pluck = 0.22;
    let tau = std::f64::consts::TAU;

    // Постоянные фазы от частоты: одна и та же нота звучит одинаково.
    // Каждая гармоника — вращающийся вектор: sin/cos обновляются сложением
    // и умножением, без вызова sin() на каждый сэмпл.
    let mut amps = [0.0f64; MAX_HARMONICS + 1];
    let mut sin_w = [0.0f64; MAX_HARMONICS + 1];
    let mut cos_w = [0.0f64; MAX_HARMONICS + 1];
    let mut sin_p = [0.0f64; MAX_HARMONICS + 1];
    let mut cos_p = [0.0f64; MAX_HARMONICS + 1];
    for k in 1..=harmonics {
        let kf = k as f64;
        let phase = ((kf * 1.7 + freq * 0.013) % 1.0) * tau;
        let step = tau * kf * freq / sr;
        let (sw, cw) = step.sin_cos();
        sin_w[k] = sw;
        cos_w[k] = cw;
        sin_p[k] = phase.sin();
        cos_p[k] = phase.cos();
        amps[k] = (1.0 / kf) * (std::f64::consts::PI * kf * pluck).sin().abs();
    }

    // Спад exp(−t·(1 + k/2)) раскладывается на общий множитель и степень,
    // которая обновляется одним умножением на гармонику.
    let decay_step = (-1.0 / sr).exp();
    let harmonic_step = (-0.5 / sr).exp();
    let fade_start = (seconds - 0.2).max(0.0);
    let mut decay = 1.0f64;
    let mut harmonic_decay = 1.0f64;

    let mut out = vec![0.0f32; n];
    for (i, slot) in out.iter_mut().enumerate() {
        let t = i as f64 / sr;
        let attack = (t / 0.004).min(1.0);
        let mut rk = 1.0f64;
        let mut sample = 0.0f64;
        for k in 1..=harmonics {
            rk *= harmonic_decay;
            sample += amps[k] * decay * rk * sin_p[k];
            let next_sin = sin_p[k] * cos_w[k] + cos_p[k] * sin_w[k];
            let next_cos = cos_p[k] * cos_w[k] - sin_p[k] * sin_w[k];
            sin_p[k] = next_sin;
            cos_p[k] = next_cos;
        }
        let fade = if t > fade_start {
            ((seconds - t) / 0.2).clamp(0.0, 1.0)
        } else {
            1.0
        };
        *slot = (sample * attack * fade) as f32;
        decay *= decay_step;
        harmonic_decay *= harmonic_step;
    }

    let peak = out.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    if peak > 0.0 {
        let gain = 0.55 / peak;
        for s in &mut out {
            *s = (*s * gain).clamp(-1.0, 1.0);
        }
    }
    out
}

/// Все струны подряд: нота, короткая пауза, следующая нота.
pub fn arpeggio(freqs: &[f64], sample_rate: u32) -> (Vec<f32>, f64) {
    let gap = (ARPEGGIO_GAP_SECONDS * sample_rate as f64) as usize;
    let note_len = (ARPEGGIO_NOTE_SECONDS * sample_rate as f64) as usize;
    let mut out = Vec::with_capacity(freqs.len() * note_len + freqs.len().saturating_sub(1) * gap);
    for (i, freq) in freqs.iter().enumerate() {
        if i > 0 {
            out.extend(std::iter::repeat_n(0.0f32, gap));
        }
        out.extend(synthesize(*freq, ARPEGGIO_NOTE_SECONDS, sample_rate));
    }
    let seconds = out.len() as f64 / sample_rate as f64;
    (out, seconds)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tone_is_not_silent_and_fits() {
        let samples = synthesize(110.0, 0.5, 48_000);
        assert_eq!(samples.len(), 24_000);
        let peak = samples.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        assert!(peak > 0.2 && peak <= 1.0, "peak {peak}");
    }

    #[test]
    fn detector_hears_its_own_tone() {
        let samples = synthesize(82.41, 0.5, 48_000);
        let (freq, clarity) =
            crate::pitch::detect_near(&samples, 48_000, 82.41 * 0.72, 82.41 * 1.4).expect("pitch");
        assert!((freq - 82.41).abs() < 0.4, "got {freq}");
        assert!(clarity > 0.5);
    }

    #[test]
    fn arpeggio_has_all_notes() {
        let (samples, seconds) = arpeggio(&[82.41, 110.0], 48_000);
        assert!(seconds > 3.5);
        assert_eq!(samples.len(), (seconds * 48_000.0) as usize);
    }
}
