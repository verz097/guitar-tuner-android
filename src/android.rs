//! Тонкая прослойка к Java-активности: разрешение на микрофон, виброотклик
//! и переход в настройки приложения. Всё остальное делает Rust.

use std::sync::atomic::{AtomicUsize, Ordering};

use android_activity::AndroidApp;
use jni::objects::{JObject, JString, JValue};
use jni::{JNIEnv, JavaVM};

static VM: AtomicUsize = AtomicUsize::new(0);
static ACTIVITY: AtomicUsize = AtomicUsize::new(0);

/// Запомнить JavaVM и активность на всё время жизни процесса.
pub fn init(app: &AndroidApp) {
    let vm_ptr = app.vm_as_ptr() as usize;
    let activity_ptr = app.activity_as_ptr() as usize;
    unsafe {
        if let Ok(vm) = JavaVM::from_raw(vm_ptr as *mut jni::sys::JavaVM) {
            if let Ok(env) = vm.attach_current_thread_permanently() {
                let activity = JObject::from_raw(activity_ptr as jni::sys::jobject);
                if let Ok(global) = env.new_global_ref(activity) {
                    let raw = global.as_obj().as_raw() as usize;
                    // Глобальная ссылка должна жить до конца процесса.
                    std::mem::forget(global);
                    ACTIVITY.store(raw, Ordering::SeqCst);
                }
            }
        }
    }
    VM.store(vm_ptr, Ordering::SeqCst);
}

fn with_activity<R>(f: impl FnOnce(&mut JNIEnv, &JObject) -> jni::errors::Result<R>) -> Option<R> {
    let vm_ptr = VM.load(Ordering::SeqCst);
    let activity_ptr = ACTIVITY.load(Ordering::SeqCst);
    if vm_ptr == 0 || activity_ptr == 0 {
        return None;
    }
    unsafe {
        let vm = JavaVM::from_raw(vm_ptr as *mut jni::sys::JavaVM).ok()?;
        // Присоединяем поток навсегда: вызовы идут с UI-потока и изредка с
        // рабочих потоков egui; отключать их посреди работы нельзя.
        let mut env = vm.attach_current_thread_permanently().ok()?;
        let activity = JObject::from_raw(activity_ptr as jni::sys::jobject);
        f(&mut env, &activity).ok()
    }
}

/// Выдано ли уже разрешение на микрофон.
pub fn has_mic_permission() -> bool {
    with_activity(|env, activity| {
        env.call_method(activity, "hasMicPermission", "()Z", &[])
            .and_then(|value| value.z())
    })
    .unwrap_or(false)
}

/// Язык приложения из Android: `ru` или `en`. Всё остальное считаем
/// английским, чтобы в интерфейсе не появилось третьего языка.
pub fn system_language() -> Option<String> {
    with_activity(|env, activity| {
        let value = env.call_method(activity, "appLanguage", "()Ljava/lang/String;", &[])?;
        let object = value.l()?;
        let string = JString::from(object);
        let text = env.get_string(&string)?;
        Ok(String::from(text))
    })
}

/// Показать системный запрос разрешения (из UI-потока активности).
pub fn request_mic_permission() {
    let _ = with_activity(|env, activity| {
        env.call_method(activity, "requestMicPermission", "()V", &[])
            .map(|_| ())
    });
}

/// Ответил ли пользователь на запрос разрешения (неважно, да или нет).
pub fn mic_permission_answered() -> bool {
    with_activity(|env, activity| {
        env.call_method(activity, "micPermissionAnswered", "()Z", &[])
            .and_then(|value| value.z())
    })
    .unwrap_or(false)
}

/// Короткая вибрация при нажатии.
pub fn buzz(milliseconds: u32) {
    let ms = milliseconds.min(60) as i32;
    let _ = with_activity(|env, activity| {
        env.call_method(activity, "buzz", "(I)V", &[JValue::Int(ms)])
            .map(|_| ())
    });
}

/// Открыть системные настройки этого приложения.
pub fn open_app_settings() {
    let _ = with_activity(|env, activity| {
        env.call_method(activity, "openAppSettings", "()V", &[])
            .map(|_| ())
    });
}
