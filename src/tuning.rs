//! Строи, ноты и частоты: всё, что приложение знает о гитаре.

use crate::i18n::Lang;

pub const STRINGS: usize = 6;
pub const MIN_FREQ: f64 = 30.0;
pub const MAX_FREQ: f64 = 2000.0;

/// Эталон для ноты A4. Обычно 440 Гц, но его можно подстроить под ансамбль
/// или запись: 432, 442, 443 Гц и любое значение в диапазоне.
pub const A4_STANDARD: f64 = 440.0;
pub const A4_MIN: f64 = 415.0;
pub const A4_MAX: f64 = 466.0;

pub fn clamp_a4(a4: f64) -> f64 {
    a4.clamp(A4_MIN, A4_MAX)
}

/// Как показать эталон: одна цифра после запятой (точки — по-английски).
pub fn fmt_a4(a4: f64, lang: Lang) -> String {
    match lang {
        Lang::Ru => format!("{a4:.1}").replace('.', ","),
        Lang::En => format!("{a4:.1}"),
    }
}

/// Насколько далеко от цели может быть нота, чтобы авторежим всё ещё считал
/// её этой струной: четыре полутона. Ближайшие струны отстоят друг от друга
/// на 400–500 центов, так что запас не даёт прыгать на соседнюю.
pub const AUTO_MAX_CENTS: f64 = 400.0;

/// Индекс ближайшей по высоте струны в настраиваемом строе `freqs`.
/// `None`, если нота слишком далека от всех целей — это шум или другой
/// инструмент, и выбирать струну наугад не стоит.
pub fn nearest_index(freq: f64, freqs: &[f64; STRINGS]) -> Option<usize> {
    if !freq.is_finite() || freq <= 0.0 {
        return None;
    }
    let mut best: Option<(usize, f64)> = None;
    for (index, &target) in freqs.iter().enumerate() {
        if !(target > 0.0) {
            continue;
        }
        let cents = (1200.0 * (freq / target).log2()).abs();
        if best.map(|(_, dist)| cents < dist).unwrap_or(true) {
            best = Some((index, cents));
        }
    }
    best.filter(|&(_, cents)| cents <= AUTO_MAX_CENTS)
        .map(|(index, _)| index)
}

pub const NOTE_NAMES: [&str; 12] = [
    "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
];

pub struct Preset {
    pub name_ru: &'static str,
    pub name_en: &'static str,
    pub freqs: [f64; STRINGS],
}

impl Preset {
    pub fn name(&self, lang: Lang) -> &'static str {
        match lang {
            Lang::Ru => self.name_ru,
            Lang::En => self.name_en,
        }
    }
}

/// Строи из приложения-прототипа, от стандартного к самому низкому.
pub const PRESETS: [Preset; 9] = [
    Preset {
        name_ru: "стандарт",
        name_en: "standard",
        freqs: [82.41, 110.0, 146.83, 196.0, 246.94, 329.63],
    },
    Preset {
        name_ru: "drop d",
        name_en: "drop D",
        freqs: [73.42, 110.0, 146.83, 196.0, 246.94, 329.63],
    },
    Preset {
        name_ru: "open g",
        name_en: "open G",
        freqs: [73.42, 98.0, 146.83, 196.0, 246.94, 293.66],
    },
    Preset {
        name_ru: "open d",
        name_en: "open D",
        freqs: [73.42, 110.0, 146.83, 185.0, 220.0, 293.66],
    },
    Preset {
        name_ru: "dadgad",
        name_en: "DADGAD",
        freqs: [73.42, 110.0, 146.83, 196.0, 220.0, 293.66],
    },
    Preset {
        name_ru: "open e",
        name_en: "open E",
        freqs: [82.41, 123.47, 164.81, 207.65, 246.94, 329.63],
    },
    Preset {
        name_ru: "на полтона ниже",
        name_en: "half step down",
        freqs: [77.78, 103.83, 138.59, 185.0, 233.08, 311.13],
    },
    Preset {
        name_ru: "на тон ниже",
        name_en: "whole step down",
        freqs: [73.42, 98.0, 130.81, 174.61, 220.0, 293.66],
    },
    Preset {
        name_ru: "drop c",
        name_en: "drop C",
        freqs: [65.41, 98.0, 130.81, 174.61, 220.0, 293.66],
    },
];

pub const STANDARD: [f64; STRINGS] = PRESETS[0].freqs;

/// Ближайшая нота в MIDI-нумерации (A4 = 69), с поправкой на эталон `a4`.
pub fn midi_of(freq: f64, a4: f64) -> i32 {
    (69.0 + 12.0 * (freq / a4).log2()).round() as i32
}

pub fn freq_of_midi(midi: i32, a4: f64) -> f64 {
    a4 * 2f64.powf((midi as f64 - 69.0) / 12.0)
}

/// Имя ближайшей ноты, например `E2`, относительно эталона `a4`.
pub fn note_name(freq: f64, a4: f64) -> String {
    let midi = midi_of(freq, a4);
    let name = NOTE_NAMES[midi.rem_euclid(12) as usize];
    format!("{}{}", name, midi.div_euclid(12) - 1)
}

/// Частота ближайшей к `freq` ноты при эталоне `a4`.
pub fn nearest_note(freq: f64, a4: f64) -> f64 {
    freq_of_midi(midi_of(freq, a4), a4)
}

/// Сдвиг на полутоны с зажимом в допустимый диапазон.
pub fn transpose(freq: f64, semitones: f64) -> f64 {
    (freq * 2f64.powf(semitones / 12.0)).clamp(MIN_FREQ, MAX_FREQ)
}

pub fn clamp_freq(freq: f64) -> f64 {
    freq.clamp(MIN_FREQ, MAX_FREQ)
}

/// Частота в привычном для языка виде: два знака после разделителя.
pub fn fmt_hz(freq: f64, lang: Lang) -> String {
    match lang {
        Lang::Ru => format!("{freq:.2}").replace('.', ","),
        Lang::En => format!("{freq:.2}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_notes() {
        assert_eq!(note_name(82.41, 440.0), "E2");
        assert_eq!(note_name(440.0, 440.0), "A4");
        assert_eq!(note_name(329.63, 440.0), "E4");
    }

    #[test]
    fn nearest_note_round_trips() {
        for preset in PRESETS {
            for freq in preset.freqs {
                let note = nearest_note(freq, 440.0);
                assert!((note - freq).abs() / freq < 0.003, "{freq} -> {note}");
            }
        }
    }

    #[test]
    fn calibration_shifts_notes() {
        let a4 = 442.0;
        for preset in PRESETS {
            for freq in preset.freqs {
                let shifted = freq * a4 / 440.0;
                let note = nearest_note(shifted, a4);
                assert!((note - shifted).abs() / shifted < 0.003);
                assert_eq!(note_name(shifted, a4), note_name(freq, 440.0));
            }
        }
    }

    #[test]
    fn auto_picks_nearest_string() {
        for (i, &freq) in PRESETS[0].freqs.iter().enumerate() {
            assert_eq!(nearest_index(freq, &PRESETS[0].freqs), Some(i));
            assert_eq!(nearest_index(freq * 1.03, &PRESETS[0].freqs), Some(i));
        }
        assert_eq!(nearest_index(73.42, &PRESETS[1].freqs), Some(0));
        assert_eq!(nearest_index(82.41, &PRESETS[1].freqs), Some(0));
        assert_eq!(nearest_index(700.0, &PRESETS[0].freqs), None);
        assert_eq!(nearest_index(0.0, &PRESETS[0].freqs), None);
    }

    #[test]
    fn a4_is_clamped() {
        assert_eq!(clamp_a4(400.0), A4_MIN);
        assert_eq!(clamp_a4(500.0), A4_MAX);
        assert_eq!(fmt_a4(442.0, Lang::Ru), "442,0");
        assert_eq!(fmt_a4(442.0, Lang::En), "442.0");
        assert_eq!(fmt_hz(82.41, Lang::Ru), "82,41");
        assert_eq!(fmt_hz(82.41, Lang::En), "82.41");
    }

    #[test]
    fn transpose_clamps() {
        assert_eq!(transpose(2000.0, 12.0), MAX_FREQ);
        assert_eq!(transpose(30.0, -12.0), MIN_FREQ);
    }
}
