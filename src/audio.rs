//! Звук через AAudio: синтез эталонных тонов на выход и живой микрофон на вход.
//! Никаких сторонних библиотек — только C-API Android из NDK.

use std::collections::VecDeque;
use std::ffi::c_void;
use std::ptr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

const AAUDIO_OK: i32 = 0;
const DIRECTION_OUTPUT: i32 = 0;
const DIRECTION_INPUT: i32 = 1;
const FORMAT_PCM_FLOAT: i32 = 2;
const PERFORMANCE_LOW_LATENCY: i32 = 12;
const CALLBACK_CONTINUE: i32 = 0;
/// Четверть секунды при 48 кГц — с запасом для окна детектора в 4096 сэмплов.
const MIC_RING_SAMPLES: usize = 8_192;

#[repr(C)]
struct AaudioStreamBuilder {
    _private: [u8; 0],
}

#[repr(C)]
struct AaudioStream {
    _private: [u8; 0],
}

type DataCallback = unsafe extern "C" fn(*mut AaudioStream, *mut c_void, *mut c_void, i32) -> i32;
type ErrorCallback = unsafe extern "C" fn(*mut AaudioStream, *mut c_void, i32);

#[link(name = "aaudio")]
extern "C" {
    fn AAudio_createStreamBuilder(builder: *mut *mut AaudioStreamBuilder) -> i32;
    fn AAudioStreamBuilder_delete(builder: *mut AaudioStreamBuilder) -> i32;
    fn AAudioStreamBuilder_setDirection(builder: *mut AaudioStreamBuilder, direction: i32);
    fn AAudioStreamBuilder_setSampleRate(builder: *mut AaudioStreamBuilder, rate: i32);
    fn AAudioStreamBuilder_setChannelCount(builder: *mut AaudioStreamBuilder, channels: i32);
    fn AAudioStreamBuilder_setFormat(builder: *mut AaudioStreamBuilder, format: i32);
    fn AAudioStreamBuilder_setPerformanceMode(builder: *mut AaudioStreamBuilder, mode: i32);
    fn AAudioStreamBuilder_setDataCallback(
        builder: *mut AaudioStreamBuilder,
        callback: Option<DataCallback>,
        user_data: *mut c_void,
    );
    fn AAudioStreamBuilder_setErrorCallback(
        builder: *mut AaudioStreamBuilder,
        callback: Option<ErrorCallback>,
        user_data: *mut c_void,
    );
    fn AAudioStreamBuilder_openStream(
        builder: *mut AaudioStreamBuilder,
        stream: *mut *mut AaudioStream,
    ) -> i32;
    fn AAudioStream_getSampleRate(stream: *mut AaudioStream) -> i32;
    fn AAudioStream_getChannelCount(stream: *mut AaudioStream) -> i32;
    fn AAudioStream_getFormat(stream: *mut AaudioStream) -> i32;
    fn AAudioStream_requestStart(stream: *mut AaudioStream) -> i32;
    fn AAudioStream_requestStop(stream: *mut AaudioStream) -> i32;
    fn AAudioStream_close(stream: *mut AaudioStream) -> i32;
}

struct Playback {
    samples: Vec<f32>,
    pos: usize,
}

struct OutState {
    channels: AtomicUsize,
    playback: Mutex<Playback>,
}

impl OutState {
    fn fill(&self, out: &mut [f32]) {
        let channels = self.channels.load(Ordering::Relaxed).max(1);
        let mut pb = self.playback.lock().unwrap();
        out.fill(0.0);
        if pb.samples.is_empty() {
            return;
        }
        let frames = out.len() / channels;
        let left = pb.samples.len().saturating_sub(pb.pos);
        let n = frames.min(left);
        for frame in 0..n {
            let sample = pb.samples[pb.pos + frame];
            for ch in 0..channels {
                out[frame * channels + ch] = sample;
            }
        }
        pb.pos += n;
        if pb.pos >= pb.samples.len() {
            pb.samples.clear();
            pb.pos = 0;
        }
    }

    fn playing(&self) -> bool {
        let pb = self.playback.lock().unwrap();
        !pb.samples.is_empty() && pb.pos < pb.samples.len()
    }

    fn stop(&self) {
        let mut pb = self.playback.lock().unwrap();
        // Отпускаем буфер тона сразу, а не держим его до следующего запуска:
        // у арпеджио это несколько мегабайт. Делает UI-поток, не аудиоколбэк.
        pb.samples = Vec::new();
        pb.pos = 0;
    }
}

struct MicRing {
    buf: VecDeque<f32>,
    channels: usize,
}

struct OutputStream {
    stream: *mut AaudioStream,
    state: Arc<OutState>,
}

impl Drop for OutputStream {
    fn drop(&mut self) {
        unsafe {
            AAudioStream_requestStop(self.stream);
            AAudioStream_close(self.stream);
        }
    }
}

struct InputStream {
    stream: *mut AaudioStream,
    ring: Arc<Mutex<MicRing>>,
    rate: u32,
}

impl Drop for InputStream {
    fn drop(&mut self) {
        unsafe {
            AAudioStream_requestStop(self.stream);
            AAudioStream_close(self.stream);
        }
    }
}

pub struct Audio {
    output: Option<OutputStream>,
    input: Option<InputStream>,
    pub output_rate: u32,
    pub mic_rate: u32,
}

impl Default for Audio {
    fn default() -> Self {
        Self::new()
    }
}

impl Audio {
    pub fn new() -> Self {
        Self {
            output: None,
            input: None,
            output_rate: 48_000,
            mic_rate: 48_000,
        }
    }

    /// Открыть выход (если ещё закрыт) и вернуть его частоту дискретизации,
    /// чтобы синтезировать тон сразу в нужном формате.
    pub fn prepare_output(&mut self) -> Result<u32, String> {
        if self.output.is_none() {
            self.open_output()?;
        }
        Ok(self.output_rate)
    }

    /// Сыграть готовый буфер (моно, частота дискретизации потока).
    pub fn play(&mut self, samples: Vec<f32>) -> Result<(), String> {
        if samples.is_empty() {
            return Ok(());
        }
        if self.output.is_none() {
            self.open_output()?;
        }
        if let Some(out) = &self.output {
            let mut guard = out.state.playback.lock().unwrap();
            guard.samples = samples;
            guard.pos = 0;
        }
        Ok(())
    }

    pub fn playing(&self) -> bool {
        self.output
            .as_ref()
            .map(|out| out.state.playing())
            .unwrap_or(false)
    }

    pub fn stop_playback(&mut self) {
        if let Some(out) = &self.output {
            out.state.stop();
        }
    }

    /// Закрыть выходной поток: пока он открыт, колбэк тихо пишет нули.
    pub fn close_output(&mut self) {
        self.stop_playback();
        self.output = None;
    }

    /// Закрыть всё аудио, например когда приложение ушло в фон.
    pub fn shutdown(&mut self) {
        self.input = None;
        self.close_output();
    }

    pub fn start_mic(&mut self) -> Result<(), String> {
        if self.input.is_some() {
            return Ok(());
        }
        let ring = Arc::new(Mutex::new(MicRing {
            buf: VecDeque::with_capacity(MIC_RING_SAMPLES),
            channels: 1,
        }));

        unsafe {
            let mut builder: *mut AaudioStreamBuilder = ptr::null_mut();
            let r = AAudio_createStreamBuilder(&mut builder);
            if r != AAUDIO_OK || builder.is_null() {
                return Err(format!("AAudio не создал поток: код {r}"));
            }
            AAudioStreamBuilder_setDirection(builder, DIRECTION_INPUT);
            AAudioStreamBuilder_setFormat(builder, FORMAT_PCM_FLOAT);
            AAudioStreamBuilder_setChannelCount(builder, 1);
            AAudioStreamBuilder_setSampleRate(builder, 0);
            AAudioStreamBuilder_setPerformanceMode(builder, PERFORMANCE_LOW_LATENCY);
            AAudioStreamBuilder_setDataCallback(
                builder,
                Some(input_callback),
                Arc::as_ptr(&ring) as *mut c_void,
            );
            AAudioStreamBuilder_setErrorCallback(builder, Some(error_callback), ptr::null_mut());

            let mut stream: *mut AaudioStream = ptr::null_mut();
            let r = AAudioStreamBuilder_openStream(builder, &mut stream);
            AAudioStreamBuilder_delete(builder);
            if r != AAUDIO_OK || stream.is_null() {
                return Err(mic_error(r));
            }

            if AAudioStream_getFormat(stream) != FORMAT_PCM_FLOAT {
                AAudioStream_close(stream);
                return Err("устройство не отдаёт звук микрофона во float".into());
            }
            let channels = AAudioStream_getChannelCount(stream).max(1) as usize;
            let rate = AAudioStream_getSampleRate(stream).max(8_000) as u32;
            {
                let mut guard = ring.lock().unwrap();
                guard.channels = channels;
            }

            let r = AAudioStream_requestStart(stream);
            if r != AAUDIO_OK {
                AAudioStream_close(stream);
                return Err(mic_error(r));
            }

            self.mic_rate = rate;
            self.input = Some(InputStream { stream, ring, rate });
        }
        Ok(())
    }

    pub fn stop_mic(&mut self) {
        self.input = None;
    }

    pub fn mic_active(&self) -> bool {
        self.input.is_some()
    }

    /// Последние `n` сэмплов микрофона в `out` (может быть меньше, пока буфер
    /// пуст). Буфер переиспользуется, поэтому вызов не аллоцирует память.
    pub fn mic_samples_into(&self, out: &mut Vec<f32>, n: usize) -> u32 {
        out.clear();
        let Some(input) = &self.input else {
            return 0;
        };
        let ring = input.ring.lock().unwrap();
        let len = ring.buf.len().min(n);
        out.reserve(len);
        out.extend(ring.buf.iter().skip(ring.buf.len() - len).copied());
        input.rate
    }

    fn open_output(&mut self) -> Result<(), String> {
        let state = Arc::new(OutState {
            channels: AtomicUsize::new(1),
            playback: Mutex::new(Playback {
                samples: Vec::new(),
                pos: 0,
            }),
        });

        unsafe {
            let mut builder: *mut AaudioStreamBuilder = ptr::null_mut();
            let r = AAudio_createStreamBuilder(&mut builder);
            if r != AAUDIO_OK || builder.is_null() {
                return Err(format!("AAudio не создал поток: код {r}"));
            }
            AAudioStreamBuilder_setDirection(builder, DIRECTION_OUTPUT);
            AAudioStreamBuilder_setFormat(builder, FORMAT_PCM_FLOAT);
            AAudioStreamBuilder_setChannelCount(builder, 1);
            AAudioStreamBuilder_setSampleRate(builder, 0);
            AAudioStreamBuilder_setPerformanceMode(builder, PERFORMANCE_LOW_LATENCY);
            AAudioStreamBuilder_setDataCallback(
                builder,
                Some(output_callback),
                Arc::as_ptr(&state) as *mut c_void,
            );
            AAudioStreamBuilder_setErrorCallback(builder, Some(error_callback), ptr::null_mut());

            let mut stream: *mut AaudioStream = ptr::null_mut();
            let r = AAudioStreamBuilder_openStream(builder, &mut stream);
            AAudioStreamBuilder_delete(builder);
            if r != AAUDIO_OK || stream.is_null() {
                return Err(format!("не удалось открыть выход звука: код {r}"));
            }

            if AAudioStream_getFormat(stream) != FORMAT_PCM_FLOAT {
                AAudioStream_close(stream);
                return Err("устройство не играет звук во float".into());
            }
            let channels = AAudioStream_getChannelCount(stream).max(1) as usize;
            let rate = AAudioStream_getSampleRate(stream).max(8_000) as u32;
            state.channels.store(channels, Ordering::Relaxed);
            self.output_rate = rate;

            let r = AAudioStream_requestStart(stream);
            if r != AAUDIO_OK {
                AAudioStream_close(stream);
                return Err(format!("не удалось запустить выход звука: код {r}"));
            }
            self.output = Some(OutputStream { stream, state });
        }
        Ok(())
    }
}

unsafe extern "C" fn output_callback(
    _stream: *mut AaudioStream,
    user_data: *mut c_void,
    audio_data: *mut c_void,
    num_frames: i32,
) -> i32 {
    if user_data.is_null() || audio_data.is_null() || num_frames <= 0 {
        return CALLBACK_CONTINUE;
    }
    let state = &*(user_data as *const OutState);
    let channels = state.channels.load(Ordering::Relaxed).max(1);
    let out =
        std::slice::from_raw_parts_mut(audio_data as *mut f32, num_frames as usize * channels);
    state.fill(out);
    CALLBACK_CONTINUE
}

unsafe extern "C" fn input_callback(
    _stream: *mut AaudioStream,
    user_data: *mut c_void,
    audio_data: *mut c_void,
    num_frames: i32,
) -> i32 {
    if user_data.is_null() || audio_data.is_null() || num_frames <= 0 {
        return CALLBACK_CONTINUE;
    }
    let ring = &*(user_data as *const Mutex<MicRing>);
    if let Ok(mut guard) = ring.lock() {
        let channels = guard.channels.max(1);
        let data =
            std::slice::from_raw_parts(audio_data as *const f32, num_frames as usize * channels);
        let frames = data.len() / channels;
        for frame in 0..frames {
            let sample = data[frame * channels];
            if guard.buf.len() >= MIC_RING_SAMPLES {
                guard.buf.pop_front();
            }
            guard.buf.push_back(sample);
        }
    }
    CALLBACK_CONTINUE
}

unsafe extern "C" fn error_callback(_stream: *mut AaudioStream, _user: *mut c_void, code: i32) {
    log::warn!("AAudio error {code}");
}

fn mic_error(code: i32) -> String {
    match code {
        -889 => "микрофон занят другим приложением".to_string(),
        -890 => "микрофон запрещён системой".to_string(),
        -898 => "нет доступа к микрофону: проверь разрешение".to_string(),
        _ => format!("не удалось открыть микрофон: код {code}"),
    }
}
