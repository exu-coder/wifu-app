mod chat;
mod http;
#[cfg(feature = "voice")]
mod stt;
#[cfg(feature = "voice")]
mod tts;
#[cfg(feature = "voice")]
mod wav;

use std::path::PathBuf;
use std::sync::OnceLock;

static STARTED: OnceLock<u16> = OnceLock::new();

fn init_logging() {
    #[cfg(target_os = "android")]
    android_logger::init_once(
        android_logger::Config::default()
            .with_max_level(log::LevelFilter::Info)
            .with_tag("wifu"),
    );
    #[cfg(not(target_os = "android"))]
    let _ = env_logger::try_init();
}

/// Called from `com.wifu.app.WifuBridge.start(filesDir, token)`.
///
/// Binds the local HTTP server synchronously, then returns the port so the
/// WebView can load the UI immediately. The server only listens on loopback.
#[no_mangle]
pub extern "system" fn Java_com_wifu_app_WifuBridge_start(
    mut env: jni::JNIEnv,
    _class: jni::objects::JClass,
    files_dir: jni::objects::JString,
    token: jni::objects::JString,
) -> jni::sys::jint {
    init_logging();

    let dir: String = match env.get_string(&files_dir) {
        Ok(value) => value.into(),
        Err(err) => {
            log::error!("invalid files directory: {err}");
            return -1;
        }
    };
    let token: String = match env.get_string(&token) {
        Ok(value) => value.into(),
        Err(err) => {
            log::error!("invalid token: {err}");
            return -1;
        }
    };

    if let Some(port) = STARTED.get() {
        return *port as jni::sys::jint;
    }

    match http::start(PathBuf::from(dir), token) {
        Ok(port) => {
            let _ = STARTED.set(port);
            port as jni::sys::jint
        }
        Err(err) => {
            log::error!("could not start server: {err}");
            -1
        }
    }
}
