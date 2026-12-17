//! Экран тюнера на egui/eframe: одна колонка, тёмная тема, крупные ноты,
//! живая стрелка по микрофону и точная подстройка выбранной струны.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use android_activity::AndroidApp;
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId,
    Frame, Layout, Margin, Pos2, Rect, RichText, Sense, Stroke, Vec2,
};

use crate::android;
use crate::audio::Audio;
use crate::i18n::Lang;
use crate::pitch;
use crate::tone;
use crate::tuning::{self, PRESETS, STRINGS};

const BG: Color32 = Color32::from_rgb(0x16, 0x16, 0x1E);
const CARD: Color32 = Color32::from_rgb(0x1D, 0x1E, 0x28);
const CARD2: Color32 = Color32::from_rgb(0x23, 0x24, 0x32);
const LINE: Color32 = Color32::from_rgb(0x30, 0x32, 0x44);
const FG: Color32 = Color32::from_rgb(0xE8, 0xEA, 0xF0);
const MUTED: Color32 = Color32::from_rgb(0x8B, 0x91, 0xA7);
const FAINT: Color32 = Color32::from_rgb(0x5F, 0x66, 0x7A);
const ACCENT: Color32 = Color32::from_rgb(0xDD, 0xA1, 0x5E);
const ACCENT2: Color32 = Color32::from_rgb(0xE8, 0xB8, 0x6A);
const GREEN: Color32 = Color32::from_rgb(0x4F, 0xD1, 0x8B);
const RED: Color32 = Color32::from_rgb(0xEF, 0x6B, 0x73);
const ON_GREEN: Color32 = Color32::from_rgb(0x06, 0x21, 0x0F);

const MAX_WIDTH: f32 = 560.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Weight {
    Regular,
    Medium,
    Bold,
}

fn font(size: f32, weight: Weight) -> FontId {
    let family = match weight {
        Weight::Regular => FontFamily::Proportional,
        Weight::Medium => {
            static MEDIUM: std::sync::OnceLock<FontFamily> = std::sync::OnceLock::new();
            MEDIUM
                .get_or_init(|| FontFamily::Name("tuner-medium".into()))
                .clone()
        }
        Weight::Bold => {
            static BOLD: std::sync::OnceLock<FontFamily> = std::sync::OnceLock::new();
            BOLD.get_or_init(|| FontFamily::Name("tuner-bold".into()))
                .clone()
        }
    };
    FontId::new(size, family)
}

fn text(value: impl Into<String>, size: f32, weight: Weight, color: Color32) -> RichText {
    RichText::new(value.into())
        .font(font(size, weight))
        .color(color)
}

enum MicState {
    Off,
    Requesting(Instant),
    Listening,
    Failed(String),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ToneKind {
    Single,
    Arpeggio,
}

struct Reading {
    freq: f64,
    /// Ясность тона (0..1): сейчас не показывается, но поле пригодится для
    /// индикатора уверенности.
    #[allow(dead_code)]
    clarity: f64,
    at: Instant,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum EditorKind {
    /// Частота выбранной струны.
    String,
    /// Эталон A4.
    A4,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Panel {
    None,
    Calibration,
    Keypad(EditorKind),
}

#[derive(Clone, Copy)]
enum Action {
    ToggleMic,
    ToggleAuto,
    ToggleLang,
    MicSettings,
    PlayTone,
    PlayArpeggio,
    Select(usize),
    Preset(usize),
    Adjust(f64),
    Semitone(i32),
    SnapNote,
    ResetTuning,
    OpenCalibration,
    CloseCalibration,
    AdjustA4(f64),
    SetA4(f64),
    OpenA4Editor,
    OpenFreqEditor,
    KeypadDigit(char),
    KeypadClear,
    KeypadBackspace,
    KeypadOk,
    KeypadCancel,
}

pub struct TunerApp {
    sel: usize,
    freqs: [f64; STRINGS],
    preset: Option<usize>,
    /// Эталон A4: все частоты и ноты считаются относительно него.
    a4: f64,
    /// Язык интерфейса: только русский или английский.
    lang: Lang,
    /// Автоподстройка: микрофон сам выбирает звучащую струну.
    auto: bool,
    /// Струна, которую авторежим слышит последние кадры.
    auto_candidate: Option<usize>,
    auto_frames: u8,
    panel: Panel,
    /// То, что набрано на цифровой клавиатуре.
    keypad: String,
    audio: Audio,
    mic: MicState,
    last: Option<Reading>,
    history: VecDeque<f64>,
    /// Последние сэмплы микрофона: буфер живёт всё время, чтобы не
    /// выделять память на каждом кадре.
    mic_buf: Vec<f32>,
    /// Детектор с собственными переиспользуемыми буферами.
    detector: pitch::Detector,
    last_heard: Option<Instant>,
    suppress_until: Option<Instant>,
    tone: Option<ToneKind>,
    tone_until: Option<Instant>,
    notice: Option<String>,
    cfg_path: Option<PathBuf>,
    was_focused: bool,
}

pub fn run(app: AndroidApp) {
    android_logger::init_once(
        android_logger::Config::default()
            .with_max_level(log::LevelFilter::Info)
            .with_tag("guitar-tuner"),
    );
    android::init(&app);

    let cfg_path = app
        .internal_data_path()
        .map(|dir| dir.join("tuner.conf"))
        .or_else(|| Some(PathBuf::from("/data/local/tmp/guitar-tuner.conf")));

    let lang = android::system_language()
        .as_deref()
        .map(Lang::from_locale)
        .unwrap_or(Lang::Ru);
    let title = lang.pick("Гитарный тюнер", "Guitar Tuner");

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([420.0, 880.0])
            .with_min_inner_size([320.0, 480.0])
            .with_title(title)
            .with_app_id("dev.guitartuner"),
        renderer: eframe::Renderer::Glow,
        android_app: Some(app),
        ..Default::default()
    };

    let result = eframe::run_native(
        title,
        options,
        Box::new(move |cc| Ok(Box::new(TunerApp::new(cc, cfg_path)))),
    );
    if let Err(err) = result {
        log::error!("eframe: {err}");
    }
}

impl TunerApp {
    fn new(cc: &eframe::CreationContext<'_>, cfg_path: Option<PathBuf>) -> Self {
        setup_fonts(&cc.egui_ctx);
        setup_style(&cc.egui_ctx);

        let cfg = cfg_path.as_deref().and_then(load_config).unwrap_or(Config {
            sel: 0,
            freqs: tuning::STANDARD,
            preset: Some(0),
            a4: tuning::A4_STANDARD,
            auto: false,
            lang: None,
        });
        // Первый запуск: берём язык Android, но только русский или
        // английский. Всё остальное — английский.
        let lang = cfg
            .lang
            .or_else(|| android::system_language().as_deref().map(Lang::from_locale))
            .unwrap_or(Lang::Ru);

        Self {
            sel: cfg.sel.min(STRINGS - 1),
            freqs: cfg.freqs,
            preset: cfg.preset,
            a4: cfg.a4,
            lang,
            auto: cfg.auto,
            auto_candidate: None,
            auto_frames: 0,
            panel: Panel::None,
            keypad: String::new(),
            audio: Audio::new(),
            mic: MicState::Off,
            last: None,
            history: VecDeque::with_capacity(5),
            mic_buf: Vec::with_capacity(4096),
            detector: pitch::Detector::new(),
            last_heard: None,
            suppress_until: None,
            tone: None,
            tone_until: None,
            notice: None,
            cfg_path,
            was_focused: false,
        }
    }

    fn target(&self) -> f64 {
        self.freqs[self.sel]
    }

    fn preset_freqs(&self, index: usize) -> [f64; STRINGS] {
        let scale = self.a4 / tuning::A4_STANDARD;
        let preset = &PRESETS[index];
        std::array::from_fn(|i| tuning::clamp_freq(preset.freqs[i] * scale))
    }

    /// Сменить эталон A4: все цели сдвигаются вместе с ним, как в обычном
    /// тюнере с калибровкой.
    fn set_a4(&mut self, value: f64) {
        let new_a4 = tuning::clamp_a4(value);
        if (new_a4 - self.a4).abs() < 1e-9 {
            return;
        }
        let ratio = new_a4 / self.a4;
        for freq in &mut self.freqs {
            *freq = tuning::clamp_freq(*freq * ratio);
        }
        self.a4 = new_a4;
        self.stop_tone();
        self.last = None;
        self.history.clear();
        self.notice = None;
        self.save();
    }

    /// Открыть цифровую клавиатуру с текущим значением.
    fn open_keypad(&mut self, kind: EditorKind) {
        let value = match kind {
            EditorKind::String => format!("{:.2}", self.target()),
            EditorKind::A4 => format!("{:.1}", self.a4),
        };
        self.keypad = match self.lang {
            Lang::Ru => value.replace('.', ","),
            Lang::En => value,
        };
        self.panel = Panel::Keypad(kind);
    }

    fn keypad_value(&self) -> Option<f64> {
        let value: f64 = self.keypad.replace(',', ".").parse().ok()?;
        if !value.is_finite() || value <= 0.0 {
            return None;
        }
        let (min, max) = match self.panel {
            Panel::Keypad(EditorKind::String) => (tuning::MIN_FREQ, tuning::MAX_FREQ),
            Panel::Keypad(EditorKind::A4) => (tuning::A4_MIN, tuning::A4_MAX),
            _ => return None,
        };
        (min..=max).contains(&value).then_some(value)
    }

    fn apply_keypad(&mut self) {
        let Some(value) = self.keypad_value() else {
            return;
        };
        match self.panel {
            Panel::Keypad(EditorKind::String) => {
                self.freqs[self.sel] = value;
                self.preset = None;
                self.last = None;
                self.history.clear();
                self.save();
                self.panel = Panel::None;
            }
            Panel::Keypad(EditorKind::A4) => {
                self.set_a4(value);
                self.panel = Panel::Calibration;
            }
            _ => {}
        }
    }

    fn keypad_digit(&mut self, key: char) {
        if self.keypad.len() >= 7 {
            return;
        }
        let separator = match self.lang {
            Lang::Ru => ',',
            Lang::En => '.',
        };
        match key {
            ',' | '.' => {
                if !self.keypad.contains(separator) {
                    if self.keypad.is_empty() {
                        self.keypad.push('0');
                    }
                    self.keypad.push(separator);
                }
            }
            digit if digit.is_ascii_digit() => {
                if self.keypad == "0" {
                    self.keypad.clear();
                }
                self.keypad.push(digit);
            }
            _ => {}
        }
    }

    fn preset_name(&self) -> &'static str {
        match self.preset {
            Some(i) => PRESETS
                .get(i)
                .map(|p| p.name(self.lang))
                .unwrap_or(self.lang.pick("свой строй", "custom")),
            None => self.lang.pick("свой строй", "custom"),
        }
    }

    /// Текст ошибки на языке интерфейса. Внутри ошибки приходят по-русски,
    /// поэтому известные сообщения переводятся здесь, у края экрана.
    fn error_text(&self, raw: &str) -> String {
        if self.lang == Lang::Ru {
            return raw.to_string();
        }
        match raw {
            "звук остановлен: приложение было в фоне" => {
                "audio stopped: the app went to the background".to_string()
            }
            "разрешение на микрофон не выдано — включи его в настройках" => {
                "microphone permission denied — enable it in settings".to_string()
            }
            "разрешение на микрофон не выдано" => {
                "microphone permission not granted".to_string()
            }
            "устройство не отдаёт звук микрофона во float" => {
                "the device does not provide microphone audio as float".to_string()
            }
            "устройство не играет звук во float" => {
                "the device does not play audio as float".to_string()
            }
            "микрофон занят другим приложением" => {
                "microphone is busy in another app".to_string()
            }
            "микрофон запрещён системой" => {
                "microphone is blocked by the system".to_string()
            }
            "нет доступа к микрофону: проверь разрешение" => {
                "no microphone access: check the permission".to_string()
            }
            other if other.starts_with("AAudio не создал поток: код ") => other
                .replace(
                    "AAudio не создал поток: код ",
                    "AAudio could not create a stream: code ",
                ),
            other if other.starts_with("не удалось открыть выход звука: код ") => {
                other.replace(
                    "не удалось открыть выход звука: код ",
                    "could not open audio output: code ",
                )
            }
            other if other.starts_with("не удалось запустить выход звука: код ") => {
                other.replace(
                    "не удалось запустить выход звука: код ",
                    "could not start audio output: code ",
                )
            }
            other if other.starts_with("не удалось открыть микрофон: код ") => {
                other.replace(
                    "не удалось открыть микрофон: код ",
                    "could not open the microphone: code ",
                )
            }
            other => other.to_string(),
        }
    }

    fn start_mic_flow(&mut self) {
        if android::has_mic_permission() {
            match self.audio.start_mic() {
                Ok(()) => {
                    self.mic = MicState::Listening;
                    self.last = None;
                    self.history.clear();
                    self.notice = None;
                }
                Err(err) => self.mic = MicState::Failed(err),
            }
        } else {
            android::request_mic_permission();
            self.mic = MicState::Requesting(Instant::now());
            self.notice = None;
        }
    }

    fn stop_mic(&mut self) {
        self.audio.stop_mic();
        self.mic = MicState::Off;
        self.last = None;
        self.history.clear();
        self.last_heard = None;
    }

    fn stop_tone(&mut self) {
        self.audio.stop_playback();
        self.tone = None;
        self.tone_until = None;
    }

    fn play_single(&mut self, freq: f64) {
        let now = Instant::now();
        match self.audio.prepare_output() {
            Ok(rate) => {
                let samples = tone::synthesize(freq, tone::TONE_SECONDS, rate);
                match self.audio.play(samples) {
                    Ok(()) => {
                        self.tone = Some(ToneKind::Single);
                        self.tone_until = Some(now + Duration::from_secs_f64(tone::TONE_SECONDS));
                        self.suppress_until =
                            Some(now + Duration::from_secs_f64(tone::TONE_SECONDS + 0.25));
                        self.last = None;
                        self.history.clear();
                        self.notice = None;
                    }
                    Err(err) => self.notice = Some(err),
                }
            }
            Err(err) => self.notice = Some(err),
        }
    }

    fn play_arpeggio(&mut self) {
        let now = Instant::now();
        match self.audio.prepare_output() {
            Ok(rate) => {
                let (samples, seconds) = tone::arpeggio(&self.freqs, rate);
                match self.audio.play(samples) {
                    Ok(()) => {
                        self.tone = Some(ToneKind::Arpeggio);
                        self.tone_until = Some(now + Duration::from_secs_f64(seconds));
                        self.suppress_until = Some(now + Duration::from_secs_f64(seconds + 0.25));
                        self.last = None;
                        self.history.clear();
                        self.notice = None;
                    }
                    Err(err) => self.notice = Some(err),
                }
            }
            Err(err) => self.notice = Some(err),
        }
    }

    /// Выбрать струну по услышанной ноте. Возвращает `true`, когда струна
    /// уже выбрана и можно показывать отклонение; пока кандидат не набрал
    /// несколько кадров подряд, показывать нечего.
    fn auto_pick(&mut self, freq: f64) -> bool {
        let Some(candidate) = tuning::nearest_index(freq, &self.freqs) else {
            self.auto_candidate = None;
            self.auto_frames = 0;
            return false;
        };
        if candidate == self.sel {
            self.auto_candidate = None;
            self.auto_frames = 0;
            return true;
        }
        if self.auto_candidate == Some(candidate) {
            self.auto_frames = self.auto_frames.saturating_add(1);
        } else {
            self.auto_candidate = Some(candidate);
            self.auto_frames = 1;
        }
        if self.auto_frames >= 3 {
            self.sel = candidate;
            self.auto_candidate = None;
            self.auto_frames = 0;
            self.last = None;
            self.history.clear();
            self.last_heard = None;
            self.save();
            true
        } else {
            // Пока струна не определилась, не показываем отклонение от
            // прежней цели: оно было бы случайным.
            self.last = None;
            self.history.clear();
            false
        }
    }

    fn handle(&mut self, ctx: &egui::Context, action: Action) {
        android::buzz(9);
        match action {
            Action::ToggleMic => {
                match self.mic {
                    MicState::Listening => self.stop_mic(),
                    MicState::Requesting(_) => {}
                    MicState::Off | MicState::Failed(_) => self.start_mic_flow(),
                }
                ctx.request_repaint();
            }
            Action::ToggleAuto => {
                self.auto = !self.auto;
                self.auto_candidate = None;
                self.auto_frames = 0;
                self.last = None;
                self.history.clear();
                if self.auto && !matches!(self.mic, MicState::Listening | MicState::Requesting(_)) {
                    self.start_mic_flow();
                }
                self.save();
                ctx.request_repaint();
            }
            Action::ToggleLang => {
                self.lang = self.lang.toggled();
                self.save();
                ctx.request_repaint();
            }
            Action::MicSettings => android::open_app_settings(),
            Action::PlayTone => {
                if self.tone == Some(ToneKind::Single) {
                    self.stop_tone();
                } else {
                    self.play_single(self.target());
                }
            }
            Action::PlayArpeggio => {
                if self.tone == Some(ToneKind::Arpeggio) {
                    self.stop_tone();
                } else {
                    self.play_arpeggio();
                }
            }
            Action::Select(i) => {
                if i < STRINGS {
                    // Ручной выбор важнее авторежима: следующая нота не должна
                    // перебивать струну, которую пользователь выбрал сам.
                    self.auto = false;
                    self.auto_candidate = None;
                    self.auto_frames = 0;
                    self.sel = i;
                    self.last = None;
                    self.history.clear();
                    self.save();
                    self.play_single(self.freqs[i]);
                }
            }
            Action::Preset(i) => {
                if i < PRESETS.len() {
                    self.freqs = self.preset_freqs(i);
                    self.preset = Some(i);
                    self.last = None;
                    self.history.clear();
                    self.save();
                }
            }
            Action::Adjust(delta) => {
                self.freqs[self.sel] = tuning::clamp_freq(self.freqs[self.sel] + delta);
                self.preset = None;
                self.last = None;
                self.history.clear();
                self.save();
            }
            Action::Semitone(steps) => {
                self.freqs[self.sel] =
                    tuning::clamp_freq(tuning::transpose(self.freqs[self.sel], steps as f64));
                self.preset = None;
                self.last = None;
                self.history.clear();
                self.save();
            }
            Action::SnapNote => {
                self.freqs[self.sel] = tuning::nearest_note(self.freqs[self.sel], self.a4);
                self.preset = None;
                self.last = None;
                self.history.clear();
                self.save();
            }
            Action::ResetTuning => {
                let index = self.preset.unwrap_or(0).min(PRESETS.len() - 1);
                self.freqs = self.preset_freqs(index);
                self.preset = Some(index);
                self.last = None;
                self.history.clear();
                self.save();
            }
            Action::OpenCalibration => {
                self.panel = Panel::Calibration;
            }
            Action::CloseCalibration => {
                self.panel = Panel::None;
            }
            Action::AdjustA4(delta) => self.set_a4(self.a4 + delta),
            Action::SetA4(value) => self.set_a4(value),
            Action::OpenA4Editor => self.open_keypad(EditorKind::A4),
            Action::OpenFreqEditor => self.open_keypad(EditorKind::String),
            Action::KeypadDigit(key) => self.keypad_digit(key),
            Action::KeypadClear => self.keypad.clear(),
            Action::KeypadBackspace => {
                self.keypad.pop();
            }
            Action::KeypadOk => self.apply_keypad(),
            Action::KeypadCancel => {
                self.panel = match self.panel {
                    Panel::Keypad(EditorKind::A4) => Panel::Calibration,
                    _ => Panel::None,
                };
            }
        }
    }

    fn tick(&mut self, ctx: &egui::Context) {
        let now = Instant::now();

        let focused = ctx.input(|i| i.focused);
        if focused {
            self.was_focused = true;
        } else if self.was_focused {
            let was_playing = self.audio.mic_active() || self.tone.is_some();
            if was_playing {
                self.notice = Some("звук остановлен: приложение было в фоне".into());
            }
            // Запрос разрешения не отменяем: системный диалог тоже забирает
            // фокус, а после ответа приложение должно продолжить слушать.
            if self.audio.mic_active() {
                self.stop_mic();
            }
            self.stop_tone();
            self.audio.shutdown();
        }

        if let MicState::Requesting(started) = self.mic {
            if android::has_mic_permission() {
                match self.audio.start_mic() {
                    Ok(()) => {
                        self.mic = MicState::Listening;
                        self.last = None;
                        self.history.clear();
                    }
                    Err(err) => self.mic = MicState::Failed(err),
                }
            } else if android::mic_permission_answered() {
                self.mic = MicState::Failed(
                    "разрешение на микрофон не выдано — включи его в настройках".into(),
                );
            } else if started.elapsed() > Duration::from_secs(20) {
                self.mic = MicState::Failed("разрешение на микрофон не выдано".into());
            } else {
                ctx.request_repaint_after(Duration::from_millis(250));
            }
        }

        if let Some(until) = self.tone_until {
            if now >= until || !self.audio.playing() {
                self.audio.stop_playback();
                self.tone = None;
                self.tone_until = None;
                self.suppress_until = Some(now + Duration::from_millis(250));
            } else {
                ctx.request_repaint_after(Duration::from_millis(120));
            }
        }

        if matches!(self.mic, MicState::Listening) {
            let suppressed = self
                .suppress_until
                .map(|until| now < until)
                .unwrap_or(false)
                || self.tone.is_some();

            if !suppressed {
                if self.suppress_until.take().is_some() {
                    self.last = None;
                    self.history.clear();
                }
                let target = self.target();
                let rate = self.audio.mic_samples_into(&mut self.mic_buf, 4096);
                if self.mic_buf.len() >= 2048 {
                    // В авторежиме слушаем весь диапазон гитары, в ручном —
                    // только окрестность выбранной струны, чтобы не путать
                    // соседние струны и октавы.
                    let (low, high) = if self.auto {
                        (50.0, 500.0)
                    } else {
                        (target * 0.72, target * 1.4)
                    };
                    if let Some((freq, clarity)) =
                        self.detector.detect(&self.mic_buf, rate, low, high)
                    {
                        if clarity > 0.55 && (!self.auto || self.auto_pick(freq)) {
                            if let Some(prev) = self.history.back() {
                                if (*prev - freq).abs() / prev > 0.03 {
                                    self.history.clear();
                                }
                            }
                            self.history.push_back(freq);
                            while self.history.len() > 5 {
                                self.history.pop_front();
                            }
                            // Медиана по пяти значениям — на стеке, без
                            // аллокации и сортировки Vec на каждом кадре.
                            let mut sorted = [0.0f64; 5];
                            let len = self.history.len();
                            for (slot, value) in sorted.iter_mut().zip(self.history.iter()) {
                                *slot = *value;
                            }
                            let sorted = &mut sorted[..len];
                            sorted.sort_unstable_by(|a, b| {
                                a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal)
                            });
                            let median = sorted[len / 2];
                            self.last = Some(Reading {
                                freq: median,
                                clarity,
                                at: now,
                            });
                            self.last_heard = Some(now);
                        }
                    }
                }
                if let Some(heard) = self.last_heard {
                    if now.duration_since(heard) > Duration::from_millis(650) {
                        self.last = None;
                        self.history.clear();
                        self.last_heard = None;
                        self.auto_candidate = None;
                        self.auto_frames = 0;
                    }
                }
            }
            ctx.request_repaint_after(Duration::from_millis(40));
        }

        if let Some(reading) = &self.last {
            if now.duration_since(reading.at) > Duration::from_millis(900) {
                self.last = None;
            }
        }
    }

    fn save(&self) {
        let Some(path) = &self.cfg_path else {
            return;
        };
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let preset = self.preset.map(|p| p as i64).unwrap_or(-1);
        let freqs = self
            .freqs
            .iter()
            .map(|f| format!("{f:.2}"))
            .collect::<Vec<_>>()
            .join(",");
        let body = format!(
            "version=4\nsel={}\npreset={}\na4={:.2}\nauto={}\nlang={}\nfreqs={}\n",
            self.sel,
            preset,
            self.a4,
            if self.auto { 1 } else { 0 },
            self.lang.code(),
            freqs
        );
        let tmp = path.with_extension("tmp");
        if std::fs::write(&tmp, body).is_ok() {
            let _ = std::fs::rename(&tmp, path);
        }
    }

    fn draw(&self, ui: &mut egui::Ui) -> Vec<Action> {
        let mut actions = Vec::new();
        let panel = Frame::new().fill(BG).inner_margin(Margin {
            left: 14,
            right: 14,
            top: 8,
            bottom: 14,
        });

        egui::CentralPanel::default().frame(panel).show(ui, |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let avail = ui.available_width();
                    let width = avail.min(MAX_WIDTH);
                    let pad = ((avail - width) * 0.5).max(0.0);
                    ui.horizontal_top(|ui| {
                        ui.add_space(pad);
                        ui.vertical(|ui| {
                            ui.set_width(width);
                            self.draw_header(ui, &mut actions);
                            ui.add_space(10.0);
                            self.draw_target(ui);
                            ui.add_space(10.0);
                            self.draw_live(ui, &mut actions);
                            ui.add_space(10.0);
                            self.draw_actions(ui, &mut actions);
                            if let Some(notice) = &self.notice {
                                ui.add_space(6.0);
                                ui.label(text(self.error_text(notice), 12.0, Weight::Regular, RED));
                            }
                            ui.add_space(16.0);
                            self.draw_strings(ui, &mut actions);
                            ui.add_space(16.0);
                            self.draw_presets(ui, &mut actions);
                            ui.add_space(16.0);
                            self.draw_tuning(ui, &mut actions);
                            ui.add_space(14.0);
                            self.draw_hint(ui);
                        });
                    });
                });
        });

        self.draw_panels(ui.ctx(), &mut actions);
        actions
    }

    fn draw_header(&self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(text(
                    self.lang.pick("ГИТАРНЫЙ ТЮНЕР", "GUITAR TUNER"),
                    10.5,
                    Weight::Medium,
                    MUTED,
                ));
                ui.add_space(1.0);
                ui.label(text(
                    self.lang.pick("тюнер", "tuner"),
                    25.0,
                    Weight::Medium,
                    FG,
                ));
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let a4_text = match self.lang {
                    Lang::Ru => format!("A4 · {} Гц", tuning::fmt_a4(self.a4, self.lang)),
                    Lang::En => format!("A4 · {} Hz", tuning::fmt_a4(self.a4, self.lang)),
                };
                let button = egui::Button::new(text(a4_text, 11.5, Weight::Medium, ACCENT2))
                    .fill(ACCENT.gamma_multiply(0.10))
                    .stroke(Stroke::new(1.0, ACCENT.gamma_multiply(0.55)))
                    .corner_radius(CornerRadius::same(255));
                if ui
                    .add(button)
                    .on_hover_text(
                        self.lang
                            .pick("настроить эталон A4", "set the A4 reference"),
                    )
                    .clicked()
                {
                    actions.push(Action::OpenCalibration);
                }

                ui.add_space(4.0);
                let lang_button = egui::Button::new(text(
                    match self.lang {
                        Lang::Ru => "RU",
                        Lang::En => "EN",
                    },
                    11.0,
                    Weight::Medium,
                    MUTED,
                ))
                .fill(CARD)
                .stroke(Stroke::new(1.0, LINE))
                .corner_radius(CornerRadius::same(255));
                if ui
                    .add_sized([44.0, 27.0], lang_button)
                    .on_hover_text(self.lang.pick(
                        "язык интерфейса: русский / английский",
                        "interface language: Russian / English",
                    ))
                    .clicked()
                {
                    actions.push(Action::ToggleLang);
                }
            });
        });
    }

    fn draw_target(&self, ui: &mut egui::Ui) {
        card(ui, |ui| {
            ui.horizontal(|ui| {
                let string_label = match self.lang {
                    Lang::Ru => format!("струна {} из 6", self.sel + 1),
                    Lang::En => format!("string {} of 6", self.sel + 1),
                };
                ui.label(text(string_label, 11.5, Weight::Regular, MUTED));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(text(self.preset_name(), 11.5, Weight::Regular, ACCENT2));
                });
            });

            let playing = self.tone.is_some();
            ui.add_space(4.0);
            ui.vertical_centered(|ui| {
                ui.label(text(
                    tuning::note_name(self.target(), self.a4),
                    70.0,
                    Weight::Regular,
                    if playing { ACCENT2 } else { FG },
                ));
                ui.add_space(2.0);
                let freq_label = match self.lang {
                    Lang::Ru => format!("{} Гц", tuning::fmt_hz(self.target(), self.lang)),
                    Lang::En => format!("{} Hz", tuning::fmt_hz(self.target(), self.lang)),
                };
                ui.label(text(freq_label, 21.0, Weight::Medium, MUTED));
            });
            ui.add_space(8.0);

            let (rect, _) =
                ui.allocate_exact_size(Vec2::new(ui.available_width(), 18.0), Sense::hover());
            let painter = ui.painter();
            let widths = [6.0, 4.5, 4.5, 3.0, 3.0, 3.0];
            let spacing = 14.0;
            let total = widths.iter().sum::<f32>() + spacing * (STRINGS as f32 - 1.0);
            let mut x = rect.center().x - total * 0.5;
            for (i, bar_width) in widths.iter().enumerate() {
                let selected = i == self.sel;
                let h = if selected { 18.0 } else { 9.0 };
                let bar = Rect::from_min_size(
                    Pos2::new(x, rect.center().y - h * 0.5),
                    Vec2::new(*bar_width, h),
                );
                let color = if selected {
                    ACCENT
                } else {
                    FG.gamma_multiply(0.28)
                };
                painter.rect_filled(bar, CornerRadius::same(3), color);
                x += bar_width + spacing;
            }
        });
    }

    fn draw_live(&self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        let now = Instant::now();
        let reading = self
            .last
            .as_ref()
            .filter(|reading| now.duration_since(reading.at) < Duration::from_millis(900));
        let listening = matches!(self.mic, MicState::Listening);
        let target = self.target();

        let cents = reading.map(|r| 1200.0 * (r.freq / target).log2());
        let (verdict, verdict_color) = if let Some(cents) = cents {
            if cents.abs() <= 5.0 {
                (self.lang.pick("в строе", "in tune").to_string(), GREEN)
            } else if cents.abs() <= 15.0 {
                (
                    if cents < 0.0 {
                        self.lang
                            .pick("чуть ниже · подтяни", "a bit flat · tighten")
                    } else {
                        self.lang.pick("чуть выше · ослабь", "a bit sharp · loosen")
                    }
                    .to_string(),
                    ACCENT2,
                )
            } else {
                (
                    if cents < 0.0 {
                        self.lang.pick("ниже · подтяни", "flat · tighten")
                    } else {
                        self.lang.pick("выше · ослабь", "sharp · loosen")
                    }
                    .to_string(),
                    RED,
                )
            }
        } else if self.tone.is_some() {
            (
                self.lang
                    .pick("играет эталонный тон", "playing the reference tone")
                    .to_string(),
                ACCENT2,
            )
        } else if listening {
            (
                if self.auto {
                    self.lang
                        .pick(
                            "играй любую струну — выберу сам",
                            "play any string — I'll pick it",
                        )
                        .to_string()
                } else {
                    match self.lang {
                        Lang::Ru => format!("играй струну {}", self.sel + 1),
                        Lang::En => format!("play string {}", self.sel + 1),
                    }
                },
                MUTED,
            )
        } else {
            (
                self.lang
                    .pick("включи микрофон", "turn on the microphone")
                    .to_string(),
                MUTED,
            )
        };

        let needle_color = if cents.map(|c| c.abs() <= 5.0).unwrap_or(false) {
            GREEN
        } else if cents.map(|c| c.abs() > 15.0).unwrap_or(false) {
            RED
        } else {
            ACCENT
        };

        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(text(
                    self.lang.pick("слышно", "heard"),
                    11.5,
                    Weight::Regular,
                    MUTED,
                ));
                ui.add_space(6.0);
                if let Some(reading) = reading {
                    ui.label(text(
                        tuning::note_name(reading.freq, self.a4),
                        12.0,
                        Weight::Medium,
                        FG,
                    ));
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let (badge_text, badge_color) = match &self.mic {
                        MicState::Off => (self.lang.pick("выкл", "off"), MUTED),
                        MicState::Requesting(_) => (self.lang.pick("запрос", "request"), ACCENT),
                        MicState::Listening => (self.lang.pick("слушаю", "listening"), GREEN),
                        MicState::Failed(_) => (self.lang.pick("ошибка", "error"), RED),
                    };
                    if self.tone.is_some() {
                        badge(ui, self.lang.pick("тон", "tone"), ACCENT2);
                    } else {
                        badge(ui, badge_text, badge_color);
                    }
                });
            });

            ui.horizontal(|ui| {
                let freq_text = reading
                    .map(|r| tuning::fmt_hz(r.freq, self.lang))
                    .unwrap_or_else(|| "—".to_string());
                ui.label(text(freq_text, 40.0, Weight::Regular, FG));
                ui.add_space(6.0);
                ui.label(text(
                    self.lang.pick("Гц", "Hz"),
                    13.0,
                    Weight::Regular,
                    MUTED,
                ));
            });

            ui.horizontal(|ui| {
                let cents_text = cents
                    .map(|c| format!("{}{}", if c >= 0.0 { "+" } else { "" }, c.round() as i64))
                    .unwrap_or_else(|| "—".to_string());
                ui.label(text(cents_text, 22.0, Weight::Medium, verdict_color));
                let unit = match self.lang {
                    Lang::Ru => "цент",
                    Lang::En => {
                        if cents.map(|c| c.round().abs() == 1.0).unwrap_or(false) {
                            "cent"
                        } else {
                            "cents"
                        }
                    }
                };
                ui.label(text(unit, 11.0, Weight::Regular, MUTED));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(text(verdict, 12.0, Weight::Regular, verdict_color));
                });
            });

            ui.add_space(6.0);
            self.draw_meter(ui, cents, needle_color);
            ui.add_space(8.0);

            let status = match &self.mic {
                MicState::Off => self
                    .lang
                    .pick(
                        "звук обрабатывается только на этом телефоне и никуда не отправляется",
                        "audio is processed only on this phone and never sent anywhere",
                    )
                    .to_string(),
                MicState::Requesting(_) => self
                    .lang
                    .pick(
                        "разреши доступ к микрофону в системном окне",
                        "allow microphone access in the system dialog",
                    )
                    .to_string(),
                MicState::Listening => {
                    if self.tone.is_some() {
                        self.lang
                            .pick("играет эталонный тон", "playing the reference tone")
                            .to_string()
                    } else if self.auto {
                        self.lang
                            .pick(
                                "авто: слушаю все струны и сам выбираю звучащую",
                                "auto: listening to all strings and picking the one playing",
                            )
                            .to_string()
                    } else {
                        self.lang
                            .pick(
                                "играй открытую струну — покажу, насколько она выше или ниже",
                                "play an open string — I'll show how sharp or flat it is",
                            )
                            .to_string()
                    }
                }
                MicState::Failed(err) => self.error_text(err),
            };
            let status_color = if matches!(self.mic, MicState::Failed(_)) {
                RED
            } else {
                MUTED
            };
            ui.label(text(status, 11.5, Weight::Regular, status_color));

            if matches!(self.mic, MicState::Failed(_)) {
                ui.add_space(4.0);
                if ui
                    .add(
                        egui::Button::new(text(
                            self.lang.pick("открыть настройки", "open settings"),
                            12.0,
                            Weight::Medium,
                            ACCENT2,
                        ))
                        .fill(Color32::TRANSPARENT)
                        .stroke(Stroke::NONE)
                        .corner_radius(CornerRadius::same(8)),
                    )
                    .clicked()
                {
                    actions.push(Action::MicSettings);
                }
            }
        });
    }

    fn draw_meter(&self, ui: &mut egui::Ui, cents: Option<f64>, needle_color: Color32) {
        let (rect, _) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), 26.0), Sense::hover());
        let painter = ui.painter();
        let bar = Rect::from_center_size(rect.center(), Vec2::new(rect.width(), 14.0));
        painter.rect_filled(
            bar,
            CornerRadius::same(7),
            Color32::from_rgb(0x10, 0x11, 0x18),
        );
        let zone = Rect::from_min_max(
            Pos2::new(bar.left() + bar.width() * 0.45, bar.top()),
            Pos2::new(bar.left() + bar.width() * 0.55, bar.bottom()),
        );
        painter.rect_filled(zone, CornerRadius::ZERO, GREEN.gamma_multiply(0.16));
        painter.rect_filled(
            Rect::from_center_size(bar.center(), Vec2::new(2.0, bar.height() - 4.0)),
            CornerRadius::same(1),
            Color32::from_rgb(0x56, 0x60, 0x78),
        );
        if let Some(cents) = cents {
            let shown = cents.clamp(-50.0, 50.0) as f32;
            let x = bar.left() + bar.width() * (0.5 + shown / 100.0);
            painter.rect_filled(
                Rect::from_center_size(Pos2::new(x, rect.center().y), Vec2::new(6.0, 24.0)),
                CornerRadius::same(3),
                needle_color,
            );
        }

        let (labels, _) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), 13.0), Sense::hover());
        let painter = ui.painter();
        painter.text(
            labels.left_top(),
            Align2::LEFT_TOP,
            "−50",
            font(10.0, Weight::Regular),
            FAINT,
        );
        painter.text(
            labels.center_top(),
            Align2::CENTER_TOP,
            "0",
            font(10.0, Weight::Regular),
            FAINT,
        );
        painter.text(
            labels.right_top(),
            Align2::RIGHT_TOP,
            "+50",
            font(10.0, Weight::Regular),
            FAINT,
        );
    }

    fn draw_actions(&self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        let listening = matches!(self.mic, MicState::Listening);
        let requesting = matches!(self.mic, MicState::Requesting(_));
        let failed = matches!(self.mic, MicState::Failed(_));

        let mic_text = if listening {
            self.lang
                .pick("остановить микрофон", "stop microphone")
        } else if requesting {
            self.lang
                .pick("разреши доступ к микрофону…", "allow microphone access…")
        } else if failed {
            self.lang.pick("попробовать снова", "try again")
        } else {
            self.lang
                .pick("включить микрофон", "turn on microphone")
        };
        let mic_fill = if listening { CARD2 } else { GREEN };
        let mic_fg = if listening { GREEN } else { ON_GREEN };
        let mic_stroke = if listening { GREEN } else { GREEN };
        let mic_button = egui::Button::new(text(mic_text, 16.0, Weight::Bold, mic_fg))
            .fill(mic_fill)
            .stroke(Stroke::new(1.0, mic_stroke))
            .corner_radius(CornerRadius::same(14));
        let width = ui.available_width();
        let response = ui.add_sized([width, 56.0], mic_button);
        if response.clicked() && !requesting {
            actions.push(Action::ToggleMic);
        }

        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let gap = ui.spacing().item_spacing.x;
            let button_width = ((ui.available_width() - gap) * 0.5).max(60.0);

            let tone_playing = self.tone == Some(ToneKind::Single);
            let tone_label = if tone_playing {
                self.lang.pick("стоп", "stop")
            } else {
                self.lang.pick("эталонный тон", "reference tone")
            };
            let tone_button = egui::Button::new(text(tone_label, 14.5, Weight::Medium, ON_GREEN))
                .fill(ACCENT)
                .stroke(Stroke::new(1.0, ACCENT))
                .corner_radius(CornerRadius::same(13));
            if ui.add_sized([button_width, 48.0], tone_button).clicked() {
                actions.push(Action::PlayTone);
            }

            let arp_playing = self.tone == Some(ToneKind::Arpeggio);
            let arp_label = if arp_playing {
                self.lang.pick("стоп", "stop")
            } else {
                self.lang.pick("все струны", "all strings")
            };
            let arp_button = egui::Button::new(text(arp_label, 14.5, Weight::Medium, ACCENT2))
                .fill(CARD2)
                .stroke(Stroke::new(1.0, LINE))
                .corner_radius(CornerRadius::same(13));
            if ui.add_sized([button_width, 48.0], arp_button).clicked() {
                actions.push(Action::PlayArpeggio);
            }
        });
    }

    fn draw_strings(&self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        ui.horizontal(|ui| {
            ui.label(text(
                self.lang.pick("струны", "strings"),
                11.0,
                Weight::Medium,
                MUTED,
            ));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let (fill, stroke, color) = if self.auto {
                    (GREEN.gamma_multiply(0.14), GREEN, GREEN)
                } else {
                    (CARD, LINE, MUTED)
                };
                let button = egui::Button::new(text(
                    if self.auto {
                        self.lang.pick("авто", "auto")
                    } else {
                        self.lang.pick("авто", "auto")
                    },
                    11.0,
                    Weight::Medium,
                    color,
                ))
                .fill(fill)
                .stroke(Stroke::new(1.0, stroke))
                .corner_radius(CornerRadius::same(255));
                if ui
                    .add_sized([68.0, 26.0], button)
                    .on_hover_text(self.lang.pick(
                        "сам определить звучащую струну",
                        "detect the playing string automatically",
                    ))
                    .clicked()
                {
                    actions.push(Action::ToggleAuto);
                }
            });
        });
        ui.add_space(3.0);
        let listening = matches!(self.mic, MicState::Listening);
        let hint = if self.auto {
            if listening {
                self.lang.pick(
                    "играй любую струну — выберу её сам",
                    "play any string — I'll pick it",
                )
            } else {
                self.lang.pick(
                    "включи микрофон — выберу струну сам",
                    "turn on the mic — I'll pick the string",
                )
            }
        } else {
            self.lang
                .pick("нажми, чтобы выбрать и услышать", "tap to select and hear")
        };
        ui.label(text(hint, 11.0, Weight::Regular, FAINT));
        ui.add_space(7.0);
        let gap = 8.0;
        let width = (ui.available_width() - gap * 2.0) / 3.0;
        for row in 0..2 {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for col in 0..3 {
                    let index = row * 3 + col;
                    if string_tile(
                        ui,
                        index,
                        self.sel == index,
                        self.freqs[index],
                        self.a4,
                        self.lang,
                        width,
                    ) {
                        actions.push(Action::Select(index));
                    }
                }
            });
        }
    }

    fn draw_presets(&self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        let current = self.preset_name();
        section_title(ui, self.lang.pick("строй", "tuning"), current);
        ui.horizontal_wrapped(|ui| {
            for (index, preset) in PRESETS.iter().enumerate() {
                let selected = self.preset == Some(index);
                let fill = if selected {
                    ACCENT.gamma_multiply(0.17)
                } else {
                    CARD
                };
                let stroke = if selected { ACCENT } else { LINE };
                let color = if selected { ACCENT2 } else { FG };
                let button =
                    egui::Button::new(text(preset.name(self.lang), 12.0, Weight::Regular, color))
                        .fill(fill)
                        .stroke(Stroke::new(1.0, stroke))
                        .corner_radius(CornerRadius::same(255));
                if ui.add(button).clicked() {
                    actions.push(Action::Preset(index));
                }
            }
        });
    }

    fn draw_tuning(&self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(text(
                    self.lang.pick("подстройка", "fine tuning"),
                    11.5,
                    Weight::Regular,
                    MUTED,
                ));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let label = match self.lang {
                        Lang::Ru => format!(
                            "{} · {} Гц",
                            tuning::note_name(self.target(), self.a4),
                            tuning::fmt_hz(self.target(), self.lang)
                        ),
                        Lang::En => format!(
                            "{} · {} Hz",
                            tuning::note_name(self.target(), self.a4),
                            tuning::fmt_hz(self.target(), self.lang)
                        ),
                    };
                    ui.label(text(label, 11.5, Weight::Medium, ACCENT2));
                });
            });
            ui.add_space(8.0);

            let gap = 7.0;
            let width = (ui.available_width() - gap * 3.0) / 4.0;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                let steps = match self.lang {
                    Lang::Ru => [("−1", -1.0), ("−0,1", -0.1), ("+0,1", 0.1), ("+1", 1.0)],
                    Lang::En => [("−1", -1.0), ("−0.1", -0.1), ("+0.1", 0.1), ("+1", 1.0)],
                };
                for (label, delta) in steps {
                    let button = egui::Button::new(text(label, 17.0, Weight::Medium, FG))
                        .fill(FG.gamma_multiply(0.06))
                        .stroke(Stroke::new(1.0, LINE))
                        .corner_radius(CornerRadius::same(11));
                    if ui.add_sized([width, 44.0], button).clicked() {
                        actions.push(Action::Adjust(delta));
                    }
                }
            });

            ui.add_space(7.0);
            let width = (ui.available_width() - gap * 2.0) / 3.0;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for (label, action) in [
                    (
                        self.lang.pick("− полутон", "− semitone"),
                        Action::Semitone(-1),
                    ),
                    (
                        self.lang.pick("+ полутон", "+ semitone"),
                        Action::Semitone(1),
                    ),
                    (self.lang.pick("к ноте", "to note"), Action::SnapNote),
                ] {
                    let button = egui::Button::new(text(label, 12.5, Weight::Regular, FG))
                        .fill(FG.gamma_multiply(0.06))
                        .stroke(Stroke::new(1.0, LINE))
                        .corner_radius(CornerRadius::same(11));
                    if ui.add_sized([width, 38.0], button).clicked() {
                        actions.push(action);
                    }
                }
            });

            ui.add_space(7.0);
            let manual = egui::Button::new(text(
                self.lang
                    .pick("ввести частоту вручную", "enter frequency manually"),
                13.0,
                Weight::Medium,
                ACCENT2,
            ))
            .fill(ACCENT.gamma_multiply(0.08))
            .stroke(Stroke::new(1.0, ACCENT.gamma_multiply(0.45)))
            .corner_radius(CornerRadius::same(11));
            if ui.add_sized([ui.available_width(), 40.0], manual).clicked() {
                actions.push(Action::OpenFreqEditor);
            }

            ui.add_space(7.0);
            ui.horizontal(|ui| {
                if ui
                    .add(
                        egui::Button::new(text(
                            self.lang.pick("вернуть строй", "reset tuning"),
                            12.5,
                            Weight::Medium,
                            ACCENT2,
                        ))
                        .fill(Color32::TRANSPARENT)
                        .stroke(Stroke::NONE)
                        .corner_radius(CornerRadius::same(8)),
                    )
                    .clicked()
                {
                    actions.push(Action::ResetTuning);
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(text(
                        self.lang.pick("30–2000 Гц", "30–2000 Hz"),
                        10.5,
                        Weight::Regular,
                        FAINT,
                    ));
                });
            });
        });
    }

    fn draw_hint(&self, ui: &mut egui::Ui) {
        let hint = self.lang.pick(
            "Нажми струну, чтобы услышать её тон, и подтягивай колок, пока звуки не сольются. \
             С микрофоном тюнер покажет отклонение; включи «авто» — и он сам определит, \
             какую струну ты играешь. Частоту можно поправить кнопками или ввести вручную, \
             а нажатие на A4 сверху меняет эталон калибровки.",
            "Tap a string to hear its tone and turn the peg until the sounds merge. \
             With the microphone the tuner shows the deviation; turn on \"auto\" and it will \
             detect which string you are playing. You can fine-tune with the buttons or enter \
             a frequency manually, and tapping A4 at the top changes the calibration reference.",
        );
        ui.vertical_centered(|ui| {
            ui.label(text(hint, 11.0, Weight::Regular, FAINT));
        });
    }

    fn draw_panels(&self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        match self.panel {
            Panel::None => {}
            Panel::Calibration => self.draw_calibration(ctx, actions),
            Panel::Keypad(kind) => self.draw_keypad(ctx, kind, actions),
        }
    }

    fn draw_calibration(&self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        let frame = Frame::new()
            .fill(CARD)
            .stroke(Stroke::new(1.0, LINE))
            .corner_radius(CornerRadius::same(20))
            .inner_margin(Margin::symmetric(18, 16));
        egui::Modal::new(egui::Id::new("tuner-a4"))
            .frame(frame)
            .backdrop_color(Color32::from_black_alpha(175))
            .show(ctx, |ui| {
                ui.set_min_width(296.0);
                ui.label(text(
                    self.lang.pick("ЭТАЛОН A4", "A4 REFERENCE"),
                    10.5,
                    Weight::Medium,
                    MUTED,
                ));
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label(text(
                        tuning::fmt_a4(self.a4, self.lang),
                        44.0,
                        Weight::Regular,
                        FG,
                    ));
                    ui.add_space(4.0);
                    ui.label(text(
                        self.lang.pick("Гц", "Hz"),
                        13.0,
                        Weight::Regular,
                        MUTED,
                    ));
                });
                ui.label(text(
                    self.lang.pick(
                        "все струны и ноты считаются от этой ноты",
                        "all strings and notes are based on this pitch",
                    ),
                    11.0,
                    Weight::Regular,
                    FAINT,
                ));
                ui.add_space(12.0);

                let gap = 7.0;
                let width = (ui.available_width() - gap * 3.0) / 4.0;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    let steps = match self.lang {
                        Lang::Ru => [("−1", -1.0), ("−0,1", -0.1), ("+0,1", 0.1), ("+1", 1.0)],
                        Lang::En => [("−1", -1.0), ("−0.1", -0.1), ("+0.1", 0.1), ("+1", 1.0)],
                    };
                    for (label, delta) in steps {
                        let button = egui::Button::new(text(label, 16.0, Weight::Medium, FG))
                            .fill(FG.gamma_multiply(0.06))
                            .stroke(Stroke::new(1.0, LINE))
                            .corner_radius(CornerRadius::same(11));
                        if ui.add_sized([width, 42.0], button).clicked() {
                            actions.push(Action::AdjustA4(delta));
                        }
                    }
                });

                ui.add_space(9.0);
                ui.horizontal_wrapped(|ui| {
                    for preset in [432.0, 440.0, 442.0, 443.0] {
                        let selected = (self.a4 - preset).abs() < 0.05;
                        let fill = if selected {
                            ACCENT.gamma_multiply(0.17)
                        } else {
                            FG.gamma_multiply(0.05)
                        };
                        let color = if selected { ACCENT2 } else { FG };
                        let button = egui::Button::new(text(
                            tuning::fmt_a4(preset, self.lang),
                            12.0,
                            Weight::Regular,
                            color,
                        ))
                        .fill(fill)
                        .stroke(Stroke::new(1.0, if selected { ACCENT } else { LINE }))
                        .corner_radius(CornerRadius::same(255));
                        if ui.add(button).clicked() {
                            actions.push(Action::SetA4(preset));
                        }
                    }
                });

                ui.add_space(12.0);
                let gap = ui.spacing().item_spacing.x;
                let width = (ui.available_width() - gap) * 0.5;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    let manual = egui::Button::new(text(
                        self.lang.pick("ввести вручную", "enter manually"),
                        12.5,
                        Weight::Medium,
                        ACCENT2,
                    ))
                    .fill(ACCENT.gamma_multiply(0.08))
                    .stroke(Stroke::new(1.0, ACCENT.gamma_multiply(0.45)))
                    .corner_radius(CornerRadius::same(11));
                    if ui.add_sized([width, 44.0], manual).clicked() {
                        actions.push(Action::OpenA4Editor);
                    }
                    let done = egui::Button::new(text(
                        self.lang.pick("готово", "done"),
                        13.0,
                        Weight::Bold,
                        ON_GREEN,
                    ))
                    .fill(GREEN)
                    .stroke(Stroke::new(1.0, GREEN))
                    .corner_radius(CornerRadius::same(11));
                    if ui.add_sized([width, 44.0], done).clicked() {
                        actions.push(Action::CloseCalibration);
                    }
                });

                ui.add_space(7.0);
                let range = match self.lang {
                    Lang::Ru => format!(
                        "диапазон {}–{} Гц",
                        tuning::fmt_a4(tuning::A4_MIN, self.lang),
                        tuning::fmt_a4(tuning::A4_MAX, self.lang)
                    ),
                    Lang::En => format!(
                        "range {}–{} Hz",
                        tuning::fmt_a4(tuning::A4_MIN, self.lang),
                        tuning::fmt_a4(tuning::A4_MAX, self.lang)
                    ),
                };
                ui.label(text(range, 10.5, Weight::Regular, FAINT));
            });
    }

    fn draw_keypad(&self, ctx: &egui::Context, kind: EditorKind, actions: &mut Vec<Action>) {
        let title = match kind {
            EditorKind::String => match self.lang {
                Lang::Ru => format!("ЧАСТОТА · СТРУНА {}", self.sel + 1),
                Lang::En => format!("FREQUENCY · STRING {}", self.sel + 1),
            },
            EditorKind::A4 => self.lang.pick("ЭТАЛОН A4", "A4 REFERENCE").to_string(),
        };
        let value = self.keypad_value();
        let shown = if self.keypad.is_empty() {
            "0".to_string()
        } else {
            self.keypad.clone()
        };

        let frame = Frame::new()
            .fill(CARD)
            .stroke(Stroke::new(1.0, LINE))
            .corner_radius(CornerRadius::same(20))
            .inner_margin(Margin::symmetric(18, 16));
        egui::Modal::new(egui::Id::new("tuner-keypad"))
            .frame(frame)
            .backdrop_color(Color32::from_black_alpha(175))
            .show(ctx, |ui| {
                ui.set_min_width(296.0);
                ui.horizontal(|ui| {
                    ui.label(text(title, 10.5, Weight::Medium, MUTED));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(text(
                            match kind {
                                EditorKind::String => self.lang.pick("30–2000 Гц", "30–2000 Hz"),
                                EditorKind::A4 => self.lang.pick("415–466 Гц", "415–466 Hz"),
                            },
                            10.5,
                            Weight::Regular,
                            FAINT,
                        ));
                    });
                });
                ui.add_space(6.0);

                Frame::new()
                    .fill(Color32::from_rgb(0x10, 0x11, 0x18))
                    .stroke(Stroke::new(1.0, LINE))
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(Margin::symmetric(12, 8))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(text(shown, 30.0, Weight::Regular, FG));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.label(text(
                                    self.lang.pick("Гц", "Hz"),
                                    12.0,
                                    Weight::Regular,
                                    MUTED,
                                ));
                            });
                        });
                    });

                ui.add_space(6.0);
                let preview = match value {
                    Some(value) => match kind {
                        EditorKind::String => {
                            let note = tuning::note_name(value, self.a4);
                            let hz = tuning::fmt_hz(value, self.lang);
                            match self.lang {
                                Lang::Ru => format!("≈ {} · {} Гц", note, hz),
                                Lang::En => format!("≈ {} · {} Hz", note, hz),
                            }
                        }
                        EditorKind::A4 => {
                            let cents = 1200.0 * (value / tuning::A4_STANDARD).log2();
                            if cents.abs() < 0.05 {
                                self.lang
                                    .pick("стандартный эталон", "standard reference")
                                    .to_string()
                            } else {
                                let text = format!("{cents:+.1}");
                                match self.lang {
                                    Lang::Ru => format!("{} цента к 440", text.replace('.', ",")),
                                    Lang::En => format!("{text} cents from 440"),
                                }
                            }
                        }
                    },
                    None => match kind {
                        EditorKind::String => self
                            .lang
                            .pick(
                                "введи частоту струны в герцах",
                                "enter the string frequency in hertz",
                            )
                            .to_string(),
                        EditorKind::A4 => self
                            .lang
                            .pick(
                                "введи эталон A4 в герцах",
                                "enter the A4 reference in hertz",
                            )
                            .to_string(),
                    },
                };
                ui.horizontal(|ui| {
                    ui.label(text(
                        preview,
                        11.0,
                        Weight::Regular,
                        if value.is_some() { ACCENT2 } else { FAINT },
                    ));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add(
                                egui::Button::new(text(
                                    self.lang.pick("очистить", "clear"),
                                    10.5,
                                    Weight::Regular,
                                    MUTED,
                                ))
                                .fill(Color32::TRANSPARENT)
                                .stroke(Stroke::NONE)
                                .corner_radius(CornerRadius::same(8)),
                            )
                            .clicked()
                        {
                            actions.push(Action::KeypadClear);
                        }
                    });
                });

                ui.add_space(9.0);
                let gap = 6.0;
                let width = (ui.available_width() - gap * 2.0) / 3.0;
                let rows = [
                    [
                        ("1", Action::KeypadDigit('1')),
                        ("2", Action::KeypadDigit('2')),
                        ("3", Action::KeypadDigit('3')),
                    ],
                    [
                        ("4", Action::KeypadDigit('4')),
                        ("5", Action::KeypadDigit('5')),
                        ("6", Action::KeypadDigit('6')),
                    ],
                    [
                        ("7", Action::KeypadDigit('7')),
                        ("8", Action::KeypadDigit('8')),
                        ("9", Action::KeypadDigit('9')),
                    ],
                    [
                        (
                            self.lang.pick(",", "."),
                            Action::KeypadDigit(match self.lang {
                                Lang::Ru => ',',
                                Lang::En => '.',
                            }),
                        ),
                        ("0", Action::KeypadDigit('0')),
                        ("<", Action::KeypadBackspace),
                    ],
                ];
                for row in rows {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        for (label, action) in row {
                            let button = egui::Button::new(text(label, 19.0, Weight::Medium, FG))
                                .fill(CARD2)
                                .stroke(Stroke::new(1.0, LINE))
                                .corner_radius(CornerRadius::same(10));
                            if ui.add_sized([width, 46.0], button).clicked() {
                                actions.push(action);
                            }
                        }
                    });
                }

                ui.add_space(10.0);
                let gap = ui.spacing().item_spacing.x;
                let width = (ui.available_width() - gap) * 0.5;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    let cancel = egui::Button::new(text(
                        self.lang.pick("отмена", "cancel"),
                        13.0,
                        Weight::Medium,
                        MUTED,
                    ))
                    .fill(CARD2)
                    .stroke(Stroke::new(1.0, LINE))
                    .corner_radius(CornerRadius::same(11));
                    if ui.add_sized([width, 44.0], cancel).clicked() {
                        actions.push(Action::KeypadCancel);
                    }
                    let valid = value.is_some();
                    let ok = egui::Button::new(text(
                        self.lang.pick("готово", "done"),
                        13.0,
                        Weight::Bold,
                        if valid { ON_GREEN } else { FAINT },
                    ))
                    .fill(if valid {
                        GREEN
                    } else {
                        FG.gamma_multiply(0.06)
                    })
                    .stroke(Stroke::new(1.0, if valid { GREEN } else { LINE }))
                    .corner_radius(CornerRadius::same(11));
                    if ui.add_sized([width, 44.0], ok).clicked() && valid {
                        actions.push(Action::KeypadOk);
                    }
                });
            });
    }
}

impl eframe::App for TunerApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.tick(&ctx);
        let actions = self.draw(ui);
        for action in actions {
            self.handle(&ctx, action);
        }
    }
}

fn card(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    Frame::new()
        .fill(CARD)
        .stroke(Stroke::new(1.0, LINE))
        .corner_radius(CornerRadius::same(18))
        .inner_margin(Margin::symmetric(14, 13))
        .show(ui, add);
}

fn badge(ui: &mut egui::Ui, label: &str, color: Color32) {
    Frame::new()
        .fill(color.gamma_multiply(0.11))
        .stroke(Stroke::new(1.0, color.gamma_multiply(0.45)))
        .corner_radius(CornerRadius::same(255))
        .inner_margin(Margin::symmetric(9, 4))
        .show(ui, |ui| {
            ui.label(text(label, 11.0, Weight::Medium, color));
        });
}

fn section_title(ui: &mut egui::Ui, title: &str, trailing: impl Into<String>) {
    ui.horizontal(|ui| {
        ui.label(text(title, 11.0, Weight::Medium, MUTED));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(text(trailing.into(), 11.0, Weight::Regular, FAINT));
        });
    });
    ui.add_space(7.0);
}

fn string_tile(
    ui: &mut egui::Ui,
    index: usize,
    selected: bool,
    freq: f64,
    a4: f64,
    lang: Lang,
    width: f32,
) -> bool {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 68.0), Sense::click());
    let painter = ui.painter();
    let border = if selected { ACCENT } else { LINE };
    let fill = if selected {
        ACCENT.gamma_multiply(0.12)
    } else {
        Color32::from_rgb(0x19, 0x1A, 0x23)
    };
    painter.rect_filled(rect, CornerRadius::same(12), border);
    painter.rect_filled(rect.shrink(1.0), CornerRadius::same(11), fill);

    painter.text(
        rect.left_top() + Vec2::new(10.0, 9.0),
        Align2::LEFT_TOP,
        match lang {
            Lang::Ru => format!("струна {}", index + 1),
            Lang::En => format!("string {}", index + 1),
        },
        font(10.0, Weight::Regular),
        MUTED,
    );
    painter.text(
        rect.right_top() + Vec2::new(-10.0, 8.0),
        Align2::RIGHT_TOP,
        tuning::note_name(freq, a4),
        font(12.5, Weight::Medium),
        if selected { ACCENT2 } else { MUTED },
    );

    // Частота — главное на плитке, поэтому она крупная, а «Гц» мелкая.
    let freq_color = if selected { ACCENT2 } else { FG };
    let freq_text = painter.layout_no_wrap(
        tuning::fmt_hz(freq, lang),
        font(21.0, Weight::Medium),
        freq_color,
    );
    let freq_pos = rect.left_bottom() + Vec2::new(10.0, -10.0 - freq_text.size().y);
    painter.galley(freq_pos, freq_text.clone(), freq_color);
    painter.text(
        freq_pos + Vec2::new(freq_text.size().x + 4.0, freq_text.size().y),
        Align2::LEFT_BOTTOM,
        lang.pick("Гц", "Hz"),
        font(10.0, Weight::Regular),
        MUTED,
    );

    response.clicked()
}

fn setup_fonts(ctx: &egui::Context) {
    // Не тянем встроенные шрифты egui (Ubuntu, Hack, иконки): на Android есть
    // Roboto с кириллицей, а встроенные добавляли к библиотеке и памяти
    // лишние ~670 КБ.
    let mut fonts = FontDefinitions::empty();

    let mut add = |key: &'static str, paths: &[&str]| -> Option<String> {
        for path in paths {
            if let Ok(bytes) = std::fs::read(path) {
                fonts
                    .font_data
                    .insert(key.to_string(), Arc::new(FontData::from_owned(bytes)));
                return Some(key.to_string());
            }
        }
        None
    };

    // Roboto есть на любом Android; список путей — запас на разные прошивки.
    let regular = add(
        "tuner-regular",
        &[
            "/system/fonts/Roboto-Regular.ttf",
            "/system/fonts/Roboto.ttf",
            "/system/fonts/RobotoFlex-Regular.ttf",
            "/system/fonts/DroidSans.ttf",
            "/system/fonts/NotoSans-Regular.ttf",
        ],
    );
    let medium = add(
        "tuner-medium",
        &[
            "/system/fonts/Roboto-Medium.ttf",
            "/system/fonts/RobotoCondensed-Medium.ttf",
        ],
    );
    let bold = add(
        "tuner-bold",
        &[
            "/system/fonts/Roboto-Bold.ttf",
            "/system/fonts/RobotoCondensed-Bold.ttf",
        ],
    );

    // Семейство — цепочка: сначала нужная жирность, затем обычный шрифт,
    // чтобы кириллица нашлась даже если отдельного начертания нет.
    let family = |first: Option<&String>| -> Vec<String> {
        let mut list = Vec::with_capacity(3);
        for name in [first, regular.as_ref(), medium.as_ref(), bold.as_ref()] {
            if let Some(name) = name {
                if !list.contains(name) {
                    list.push(name.clone());
                }
            }
        }
        list
    };

    let proportional = family(regular.as_ref());
    fonts
        .families
        .insert(FontFamily::Proportional, proportional.clone());
    fonts
        .families
        .insert(FontFamily::Monospace, proportional);
    fonts.families.insert(
        FontFamily::Name("tuner-medium".into()),
        family(medium.as_ref().or(regular.as_ref())),
    );
    fonts.families.insert(
        FontFamily::Name("tuner-bold".into()),
        family(bold.as_ref().or(medium.as_ref()).or(regular.as_ref())),
    );

    ctx.set_fonts(fonts);
}

fn setup_style(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = BG;
    visuals.window_fill = CARD;
    visuals.extreme_bg_color = Color32::from_rgb(0x10, 0x11, 0x18);
    visuals.override_text_color = Some(FG);
    visuals.selection.bg_fill = ACCENT.gamma_multiply(0.35);
    visuals.selection.stroke = Stroke::new(1.0, ACCENT);
    visuals.widgets.noninteractive.bg_fill = CARD;
    visuals.widgets.inactive.bg_fill = CARD2;
    visuals.widgets.hovered.bg_fill = CARD2;
    visuals.widgets.active.bg_fill = CARD2;
    ctx.set_visuals(visuals);

    let mut style = (*ctx.global_style()).clone();
    style.spacing.item_spacing = Vec2::new(8.0, 10.0);
    style.spacing.button_padding = Vec2::new(10.0, 6.0);
    style.visuals.window_corner_radius = CornerRadius::same(16);
    ctx.set_global_style(style);
}

struct Config {
    sel: usize,
    freqs: [f64; STRINGS],
    preset: Option<usize>,
    a4: f64,
    auto: bool,
    lang: Option<Lang>,
}

fn load_config(path: &Path) -> Option<Config> {
    let body = std::fs::read_to_string(path).ok()?;
    let mut sel = 0usize;
    let mut preset = Some(0usize);
    let mut freqs = tuning::STANDARD;
    let mut a4 = tuning::A4_STANDARD;
    let mut auto = false;
    let mut lang = None;
    for line in body.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        match key.trim() {
            "sel" => sel = value.trim().parse().unwrap_or(0),
            "auto" => auto = value.trim() == "1",
            "lang" => lang = Lang::from_code(value),
            "a4" => {
                if let Ok(parsed) = value.trim().parse::<f64>() {
                    if parsed.is_finite() {
                        a4 = tuning::clamp_a4(parsed);
                    }
                }
            }
            "preset" => {
                let parsed: i64 = value.trim().parse().unwrap_or(-1);
                preset = if parsed >= 0 && (parsed as usize) < PRESETS.len() {
                    Some(parsed as usize)
                } else if parsed < 0 {
                    None
                } else {
                    Some(0)
                };
            }
            "freqs" => {
                let parsed: Vec<f64> = value
                    .split(',')
                    .filter_map(|item| item.trim().parse::<f64>().ok())
                    .collect();
                if parsed.len() == STRINGS && parsed.iter().all(|f| f.is_finite()) {
                    for (dst, src) in freqs.iter_mut().zip(parsed) {
                        *dst = tuning::clamp_freq(src);
                    }
                }
            }
            _ => {}
        }
    }
    Some(Config {
        sel: sel.min(STRINGS - 1),
        freqs,
        preset,
        a4,
        auto,
        lang,
    })
}
