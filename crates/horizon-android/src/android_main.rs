// Android's native entry point. The simulation and renderer are shared with desktop.

pub mod android_resources;
pub mod content_files;
pub mod horizon_releases;
pub mod ime_edit;
pub mod jar_transpiler;
pub mod official_install;
pub mod resource_install;
pub mod mod_list;
pub type Result<T> = horizon_client::Result<T>;
pub use horizon_client::logging;
pub use horizon_client::android_osk as osk;

#[allow(dead_code, clippy::collapsible_match)]
// Shared vanilla match structure and desktop harnesses.
// Game lives in horizon_client::game; accessed via crate::game_launch.
#[path = "android/game_launch.rs"]
mod game_launch;
#[path = "android/launcher.rs"]
mod launcher;
// Share the desktop launcher's actual search, compatibility checks, downloads,
// dependency resolution and Java content porting; GPUI itself is desktop-only.
// These files are formatted in the launcher's separate Rust 2021 workspace.
#[rustfmt::skip]
#[allow(dead_code)]
#[path = "launcher/account.rs"]
mod account;
#[rustfmt::skip]
#[allow(dead_code)]
#[path = "launcher/browser.rs"]
mod browser;
#[path = "android.rs"]
pub(crate) mod android;
#[path = "android/dns.rs"]
mod android_dns;
#[path = "android/catalog.rs"]
mod catalog;
#[path = "android/device_preferences.rs"]
mod device_preferences;
#[path = "android/device_runtime.rs"]
mod device_runtime;
#[path = "android/diagnostics.rs"]
mod diagnostics;
#[path = "android/display.rs"]
mod display;
#[path = "android/document_bridge.rs"]
mod document_bridge;
#[path = "android/document_provider.rs"]
mod document_provider;
#[path = "android/document_store.rs"]
mod document_store;
#[path = "android/documents.rs"]
mod documents;
#[path = "android/exit_reports.rs"]
mod exit_reports;
#[path = "android/gallery.rs"]
mod gallery;
#[path = "android/native_ime.rs"]
mod native_ime;
#[path = "android/performance.rs"]
mod performance;
#[path = "android/platform.rs"]
mod platform;
#[rustfmt::skip]
#[allow(dead_code)]
#[path = "launcher/proxy.rs"]
mod proxy;
#[path = "android/search_queue.rs"]
mod search_queue;
#[path = "android/secure_store.rs"]
mod secure_store;
#[path = "android/shader_catalog.rs"]
mod shader_catalog;
#[path = "android/updater.rs"]
mod updater;
#[rustfmt::skip]
#[allow(dead_code)]
#[path = "launcher/skins.rs"]
mod skins;
// The shared account protocol needs only the launcher's version and data path.
mod backend {
    pub const VERSION: &str = "26.4.1";
    static HOME: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
    pub fn initialize(home: std::path::PathBuf) {
        let _ = HOME.set(home);
    }
    pub fn game_home() -> std::path::PathBuf {
        data_dir()
    }
    pub fn game_mod_api_level() -> Option<u32> {
        Some(1)
    }
    pub fn data_dir() -> std::path::PathBuf {
        HOME.get().expect("android_main sets account home").clone()
    }
}

use std::cell::RefCell;
pub(crate) fn keyboard_mouse_input() -> bool {
    horizon_client::android_runtime::active_input() == catalog::InputHost::KeyboardMouse
}
pub(crate) fn configure_input_mode(mode: catalog::InputHost) {
    horizon_client::android_runtime::configure_input(mode);
}
pub(crate) fn touch_visible() -> bool {
    horizon_client::android_runtime::active_input() == catalog::InputHost::Touch
}
pub(crate) fn touch_input(touch: bool) {
    horizon_client::android_runtime::note_input(if touch {
        catalog::InputHost::Touch
    } else {
        catalog::InputHost::KeyboardMouse
    });
}
pub(crate) fn save_input_mode() {
    APP.with(|app| {
        if let Some(home) = app.borrow().as_ref().and_then(|a| a.internal_data_path()) {
            let mut config = catalog::Config::load(&home);
            let mode = horizon_client::android_runtime::input_mode();
            if config.input_host != mode {
                config.input_host = mode;
                if let Err(e) = config.save(&home) {
                    log::warn!("Saving input mode: {e}");
                }
            }
        }
    });
}
pub(crate) const PUBLIC_BUILD: bool = match option_env!("HORIZON_ANDROID_PUBLIC") {
    Some(value) => value.len() == 1 && value.as_bytes()[0] == b'1',
    None => false,
};

#[unsafe(no_mangle)]
fn android_on_create(state: &winit::platform::android::activity::OnCreateState<'_>) {
    init_logging();
    
    if let Err(error) =
        unsafe { native_ime::initialize(state.vm_as_ptr().cast(), state.activity_as_ptr().cast()) }
    {
        log::error!("Android system keyboard initialization: {error}");
    }
}
use winit::{
    event_loop::EventLoop,
    platform::android::{EventLoopBuilderExtAndroid, activity::AndroidApp},
};

horizon_core::horizon_tls! {
    static APP: RefCell<Option<AndroidApp>> = const { RefCell::new(None) };
}

pub(crate) fn android_event_loop() -> std::result::Result<EventLoop<()>, winit::error::EventLoopError> {
    APP.with(|app| {
        EventLoop::builder()
            .with_android_app(
                app.borrow()
                    .as_ref()
                    .expect("android_main sets APP")
                    .clone(),
            )
            .build()
    })
}

fn init_logging() {
    let trace_gles = !PUBLIC_BUILD && std::env::var_os("HORIZON_GLES_TRACE").is_some();
    let mut logger = android_logger::Config::default()
        .with_max_level(if trace_gles {
            log::LevelFilter::Trace
        } else {
            log::LevelFilter::Info
        })
        .with_tag("Horizon");
    if trace_gles {
        logger = logger.with_filter(
            android_logger::FilterBuilder::new()
                .parse("info,wgpu_hal::gles=trace,wgpu_core::device=debug")
                .build(),
        );
    }
    struct LocalLogger(android_logger::AndroidLogger);
    impl log::Log for LocalLogger {
        fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
            log::Log::enabled(&self.0, metadata)
        }
        fn log(&self, record: &log::Record<'_>) {
            if !self.enabled(record.metadata()) {
                return;
            }
            log::Log::log(&self.0, record);
            diagnostics::log_line(record.level(), record.target(), &record.args().to_string());
        }
        fn flush(&self) {
            diagnostics::request_flush();
        }
    }
    static LOGGER: std::sync::OnceLock<LocalLogger> = std::sync::OnceLock::new();
    let logger = LOGGER.get_or_init(|| LocalLogger(android_logger::AndroidLogger::new(logger)));
    if log::set_logger(logger).is_ok() {
        log::set_max_level(if trace_gles {
            log::LevelFilter::Trace
        } else {
            log::LevelFilter::Info
        });
    }
}

#[unsafe(no_mangle)]
fn android_main(app: AndroidApp) {
    
    use winit::platform::android::activity::input::Axis;
    for axis in [
        Axis::Vscroll,
        Axis::Hscroll,
        Axis::RelativeX,
        Axis::RelativeY,
    ] {
        app.enable_motion_axis(axis);
    }
    init_logging();
    let Some(home) = app.internal_data_path() else {
        log::error!("Android supplied no application data directory");
        return;
    };
    backend::initialize(home.clone());
    horizon_client::logging::set_private_home(home.clone());
    if let Err(error) = diagnostics::initialize(&home, serde_json::json!({})) {
        log::error!("Cannot initialize local diagnostics: {error}");
    }
    horizon_client::android_runtime::set_phase_hook(|phase| {
        diagnostics::heartbeat(phase, || serde_json::json!({}));
    });
    if let Ok(vm) = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr().cast()) } {
        secure_store::initialize(vm);
    }
    struct ProcessExitGuard;
    impl Drop for ProcessExitGuard {
        fn drop(&mut self) {
            diagnostics::finish();
            platform::finish();
            APP.with(|slot| *slot.borrow_mut() = None);
            std::process::exit(0);
        }
    }
    let _exit_guard = ProcessExitGuard;
    let engine_data = app.asset_manager().open(c"engine-data.zip");
    APP.with(|slot| *slot.borrow_mut() = Some(app));
    let Some(cache) = platform::cache_dir() else {
        log::error!("Android supplied no application cache directory");
        return;
    };
    horizon_client::android_runtime::configure_cache_dir(cache.clone());
    unsafe {
        std::env::set_var("TMPDIR", &cache);
    }
    crate::official_install::configure_download_cache_dir(cache);
    horizon_client::android_runtime::install_open_url(platform::open_url);
    horizon_client::android_runtime::install_ime_multiline(platform::show_multiline);
    horizon_client::android_runtime::install_ime_set_text(platform::set_text);
    horizon_client::android_runtime::install_open_documents(platform::open_documents);
    horizon_client::android_runtime::install_poll_gamepads(platform::poll_gamepad_connections);
    horizon_client::android_runtime::install_diagnostics(
        horizon_client::android_runtime::DiagnosticsHooks {
            summary: || diagnostics::summary(&std::env::current_dir().unwrap_or_default()),
            export: || {
                diagnostics::export(&std::env::current_dir().unwrap_or_default())
                    .map(|p| p.display().to_string())
            },
        },
    );
    horizon_protocol::install_system_srv_lookup(android_dns::query_srv);
    horizon_client_input::clipboard::install_platform_clipboard(
        platform::clipboard_get,
        platform::clipboard_set,
    );
    horizon_client::android_runtime::install_clipboard(
        horizon_client::android_runtime::ClipboardHooks {
            get: platform::clipboard_get,
            set: |text| { platform::clipboard_set(text); true },
        },
    );
    horizon_client::android_runtime::install_gallery_save(gallery::save);
    horizon_client::android_runtime::install_vibrate(
        horizon_client::android_runtime::VibrateHooks {
            vibrate: platform::vibrate,
            cancel: platform::cancel_vibration,
        },
    );
    horizon_client::android_runtime::install_ime(
        horizon_client::android_runtime::ImeHooks {
            show: platform::show,
            hide: platform::hide,
            poll: || {
                platform::poll()
                    .into_iter()
                    .filter_map(|op| match op {
                        horizon_client::android_osk::Output::Backspace => {
                            Some(horizon_client::android_runtime::ImeEvent::Backspace)
                        }
                        horizon_client::android_osk::Output::Enter => {
                            Some(horizon_client::android_runtime::ImeEvent::Enter)
                        }
                        horizon_client::android_osk::Output::Text(t) => {
                            Some(horizon_client::android_runtime::ImeEvent::Text(t))
                        }
                        horizon_client::android_osk::Output::Close => {
                            Some(horizon_client::android_runtime::ImeEvent::Close)
                        }
                        _ => None,
                    })
                    .collect()
            },
        },
    );
    if let Err(error) =
        std::fs::create_dir_all(&home).and_then(|()| std::env::set_current_dir(&home))
    {
        log::error!("Cannot open {}: {error}", home.display());
        return;
    }
    #[cfg(debug_assertions)]
    if secure_store::development_probe() {
        std::process::exit(0);
    }
    horizon_client::crash::install(home.clone(), "client");
    exit_reports::install(&home);
    let _ = std::fs::remove_file(home.join("android-error.txt"));
    if let Some(mut data) = engine_data {
        let zip_path = home.join("engine-data.zip");
        let stamp_path = home.join("engine-data.version");
        let stamp = format!(
            "{}:{}:{}",
            env!("CARGO_PKG_VERSION"),
            option_env!("HORIZON_ANDROID_BUILD_COMMIT").unwrap_or(""),
            data.length(),
        );
        let up_to_date = zip_path.is_file()
            && std::fs::read_to_string(&stamp_path)
                .map(|s| s == stamp)
                .unwrap_or(false);
        if !up_to_date {
            let copied = (|| -> std::io::Result<()> {
                let mut file = std::fs::File::create(home.join("engine-data.partial"))?;
                std::io::copy(&mut data, &mut file)?;
                drop(file);
                std::fs::rename(home.join("engine-data.partial"), &zip_path)?;
                std::fs::write(&stamp_path, &stamp)
            })();
            if let Err(error) = copied {
                log::error!("Cannot unpack engine data: {error}");
            }
        }
    }
    let mut launcher = launcher::Launcher::new(home.clone());
    let result = android_event_loop()
        .map_err(|e| -> Box<dyn std::error::Error + Send + Sync> { e.into() })
        .and_then(|events| events.run_app(&mut launcher).map_err(Into::into));
    if let Err(error) = result {
        log::error!("Horizon: {error}");
        diagnostics::record_error(&error.to_string());
        horizon_client::crash::report_error(&home, "client", &*error);
        let _ = std::fs::write(home.join("android-error.txt"), error.to_string());
    }
    // Winit permits one EventLoop per process. NativeActivity otherwise keeps
    // this process cached after Quit or unwind, making the next launch fail with
    // "The EventLoop can't be recreated".
    drop(launcher);
    drop(_exit_guard);
}
