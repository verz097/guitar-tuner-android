//! Точка входа для Android и общие модули. Всё приложение — этот Rust-код:
//! NativeActivity только поднимает процесс и просит разрешение на микрофон.

pub mod i18n;
pub mod pitch;
pub mod tone;
pub mod tuning;

#[cfg(target_os = "android")]
mod android;
#[cfg(target_os = "android")]
mod app;
#[cfg(target_os = "android")]
mod audio;

/// Эту функцию вызывает прослойка `android-activity` из NativeActivity.
#[cfg(target_os = "android")]
#[allow(improper_ctypes_definitions)]
#[no_mangle]
pub extern "C" fn android_main(app: android_activity::AndroidApp) {
    app::run(app);
}
