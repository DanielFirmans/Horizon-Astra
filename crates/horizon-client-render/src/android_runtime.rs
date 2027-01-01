// Adapted from Starling (https://github.com/starling-client/starling, `android` branch at
// 150a414b09a1, the input part of `crates/horizon-client-render/src/android_runtime.rs`), written
// by Vasysik and the Starling contributors. Copyright (c) 2026 Ludovic Marie and the Horizon
// contributors, under the same MIT license as Horizon (LICENSE at the repository root).

//! The Android input runtime: which input device is in charge, the connected
//! controllers and the keypad profile, held once for the whole process. The
//! Android event backend, the options screen and the game all reach the same
//! state through these functions, from whichever thread delivers the event.
//!
//! Pure state over [`android_gamepad`](crate::android_gamepad) and
//! [`keypad`](crate::keypad): nothing here talks to the OS, so it builds and is
//! tested on every platform; only the Android build feeds it.
pub mod graphics_startup;

use crate::android_gamepad::{Devices, InputMode, Selection};
use crate::gamepad::PadState;
use crate::keypad::{Keypad, Settings};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};
use winit::event::{DeviceEvent, ElementState};
use winit::keyboard::KeyCode;

static SELECTION: LazyLock<Mutex<Selection>> = LazyLock::new(Mutex::default);
static GAMEPADS: LazyLock<Mutex<Devices>> = LazyLock::new(Mutex::default);
static KEYPAD: LazyLock<Mutex<Keypad>> = LazyLock::new(Mutex::default);
static KEYPAD_ENABLED: AtomicBool = AtomicBool::new(false);

/// A lock that a panic elsewhere never makes unusable: the state stays
/// consistent between calls, so input keeps working.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The input mode picked in the options.
pub fn input_mode() -> InputMode {
    lock(&SELECTION).mode()
}

/// The device in charge now (never `Auto`).
pub fn active_input() -> InputMode {
    lock(&SELECTION).active()
}

/// Pick an input mode. A change lets go of every held controller and keypad
/// input, so nothing stays pressed across the switch.
pub fn configure_input(mode: InputMode) {
    let changed = lock(&SELECTION).configure(mode);
    if changed {
        clear_gamepads();
        clear_keypad();
    }
}

/// A device of `kind` was used: in `Auto` it takes over. Returns whether it
/// may act (false when the player picked another mode). Leaving the
/// controller lets go of its held buttons.
pub fn note_input(kind: InputMode) -> bool {
    let (accepted, left_controller) = {
        let mut selection = lock(&SELECTION);
        let was = selection.active();
        let accepted = selection.note(kind);
        (
            accepted,
            accepted && was == InputMode::Controller && kind != InputMode::Controller,
        )
    };
    if left_controller {
        clear_gamepads();
    }
    accepted
}

/// A raw event of the controller with Android device id `id`: motion axes
/// and buttons by Android code. Returns whether the event was a controller's
/// (the caller then keeps it from other handlers); a meaningful one also
/// notes the controller as used. A removed device forgets every controller,
/// the platform then lists those still there ([`retain_gamepads`]).
pub fn gamepad_event(id: i32, event: &DeviceEvent) -> bool {
    let activity = {
        let mut devices = lock(&GAMEPADS);
        match *event {
            DeviceEvent::Motion { axis, value } => devices.axis(id, axis, value),
            DeviceEvent::Button { button, state } => {
                devices.key(id, button, state == ElementState::Pressed)
            }
            DeviceEvent::Removed => {
                devices.clear();
                false
            }
            _ => return false,
        }
    };
    if activity {
        note_input(InputMode::Controller);
    }
    true
}

/// Forget the controllers that are no longer connected.
pub fn retain_gamepads(ids: &[i32]) {
    lock(&GAMEPADS).retain(ids);
}

/// Let go of every controller's held input.
pub fn clear_gamepads() {
    lock(&GAMEPADS).clear();
}

/// The Android device id of the controller in charge (for its rumble), if a
/// controller is the active input.
pub fn active_gamepad_id() -> Option<i32> {
    if active_input() != InputMode::Controller {
        return None;
    }
    lock(&GAMEPADS).active_id()
}

/// The controller in charge as a pad, once per frame; nothing while another
/// device is the active input.
pub fn gamepad_state() -> PadState {
    if active_input() != InputMode::Controller {
        return PadState::default();
    }
    lock(&GAMEPADS).poll()
}

/// Use this keypad profile, on or off as it says.
pub fn configure_keypad_settings(settings: &Settings) {
    lock(&KEYPAD).configure(settings);
    KEYPAD_ENABLED.store(settings.enabled, Ordering::Relaxed);
}

/// Turn the keypad profile on or off, letting go of its held keys.
pub fn configure_keypad(enabled: bool) {
    KEYPAD_ENABLED.store(enabled, Ordering::Relaxed);
    clear_keypad();
}

pub fn keypad_enabled() -> bool {
    KEYPAD_ENABLED.load(Ordering::Relaxed)
}

/// A key event for the keypad profile. Returns true when the profile is on
/// and the key is one of its own (the caller keeps it from the game's
/// keyboard input).
pub fn keypad_key(key: KeyCode, down: bool) -> bool {
    keypad_enabled() && lock(&KEYPAD).key(key, down)
}

/// Let go of every key the keypad profile holds.
pub fn clear_keypad() {
    lock(&KEYPAD).clear();
}

/// The keypad profile's held actions as a pad, once per frame.
pub fn keypad_state() -> PadState {
    lock(&KEYPAD).poll()
}

/// The keypad profile and the controller in charge together, once per frame:
/// what the game's controller path reads on Android.
pub fn pad_state() -> PadState {
    keypad_state().merge(&gamepad_state())
}

static CACHE_DIR: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
pub fn configure_cache_dir(dir: std::path::PathBuf) {
    let _ = CACHE_DIR.set(dir);
}
pub fn cache_dir() -> Option<std::path::PathBuf> {
    CACHE_DIR.get().cloned()
}

static ATLAS_LIMIT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(16384);
pub fn configure_atlas_limit(limit: u32) {
    ATLAS_LIMIT.store(limit, Ordering::Relaxed);
}
pub fn atlas_limit() -> u32 {
    ATLAS_LIMIT.load(Ordering::Relaxed)
}

static WORKER_LIMIT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
pub fn configure_worker_limit(limit: u32) {
    WORKER_LIMIT.store(limit.min(64), Ordering::Relaxed);
}
pub fn limit_workers(requested: usize) -> usize {
    let limit = WORKER_LIMIT.load(Ordering::Relaxed);
    if limit == 0 {
        requested.max(1)
    } else {
        requested.max(1).min(limit as usize)
    }
}

static GPU_BATCHING: AtomicBool = AtomicBool::new(false);
static OPEN_GL: AtomicBool = AtomicBool::new(false);
static PREFER_VULKAN: AtomicBool = AtomicBool::new(false);
pub fn configure_graphics(open_gl: bool) {
    OPEN_GL.store(open_gl, Ordering::Relaxed);
    PREFER_VULKAN.store(!open_gl, Ordering::Relaxed);
}
pub fn set_prefer_vulkan(prefer: bool) {
    PREFER_VULKAN.store(prefer, Ordering::Relaxed);
    if prefer {
        OPEN_GL.store(false, Ordering::Relaxed);
    }
}
pub fn graphics_api() -> crate::graphics::GraphicsApi {
    if OPEN_GL.load(Ordering::Relaxed) {
        crate::graphics::GraphicsApi::OpenGl
    } else if PREFER_VULKAN.load(Ordering::Relaxed) {
        crate::graphics::GraphicsApi::Vulkan
    } else {
        crate::graphics::GraphicsApi::Auto
    }
}
pub fn configure_gpu(batching: bool) {
    GPU_BATCHING.store(batching, Ordering::Relaxed);
}
pub fn gpu_batching() -> bool {
    GPU_BATCHING.load(Ordering::Relaxed)
}
pub fn compatibility() -> bool {
    cfg!(target_os = "android") && !GPU_BATCHING.load(Ordering::Relaxed)
}

static ADRENO_SPLIT_SOLID: AtomicBool = AtomicBool::new(true);
static VULKAN_EARLY_DEPTH: AtomicBool = AtomicBool::new(false);
static ADRENO_FLAT_DRAWS: AtomicBool = AtomicBool::new(false);
pub fn configure_gpu_experiments(split_solid: bool, early_depth: bool, flat_draws: bool) {
    ADRENO_SPLIT_SOLID.store(split_solid, Ordering::Relaxed);
    VULKAN_EARLY_DEPTH.store(early_depth, Ordering::Relaxed);
    ADRENO_FLAT_DRAWS.store(flat_draws, Ordering::Relaxed);
}
pub fn adreno_split_solid() -> bool {
    ADRENO_SPLIT_SOLID.load(Ordering::Relaxed)
}
pub fn vulkan_early_depth() -> bool {
    VULKAN_EARLY_DEPTH.load(Ordering::Relaxed)
}
pub fn adreno_flat_draws() -> bool {
    ADRENO_FLAT_DRAWS.load(Ordering::Relaxed)
}

/// Hooks supplied by the Android host to bridge the system clipboard.
#[derive(Clone, Copy)]
pub struct ClipboardHooks {
    pub get: fn() -> Option<String>,
    pub set: fn(&str) -> bool,
}
static CLIPBOARD: std::sync::OnceLock<ClipboardHooks> = std::sync::OnceLock::new();
pub fn install_clipboard(hooks: ClipboardHooks) {
    let _ = CLIPBOARD.set(hooks);
}
pub fn clipboard_get() -> Option<String> {
    CLIPBOARD.get().and_then(|h| (h.get)())
}
pub fn clipboard_set(text: &str) -> bool {
    CLIPBOARD.get().is_some_and(|h| (h.set)(text))
}

/// Event emitted by the Android soft keyboard bridge (`platform::poll`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImeEvent {
    Backspace,
    Enter,
    Text(String),
    Close,
}

/// Hooks supplied by the Android host to bridge the native soft keyboard (IME).
#[derive(Clone, Copy)]
pub struct ImeHooks {
    pub show: fn(&str),
    pub hide: fn(),
    pub poll: fn() -> Vec<ImeEvent>,
}
static IME: std::sync::OnceLock<ImeHooks> = std::sync::OnceLock::new();
pub fn install_ime(hooks: ImeHooks) {
    let _ = IME.set(hooks);
}
pub fn ime_show(text: &str) {
    if let Some(h) = IME.get() {
        (h.show)(text);
    }
}
pub fn ime_hide() {
    if let Some(h) = IME.get() {
        (h.hide)();
    }
}
pub fn ime_poll() -> Vec<ImeEvent> {
    IME.get().map_or_else(Vec::new, |h| (h.poll)())
}

static IME_MULTILINE: std::sync::OnceLock<fn(&str)> = std::sync::OnceLock::new();
pub fn install_ime_multiline(hook: fn(&str)) {
    let _ = IME_MULTILINE.set(hook);
}
pub fn ime_show_multiline(text: &str) {
    if let Some(hook) = IME_MULTILINE.get() {
        hook(text);
    } else {
        ime_show(text);
    }
}

static IME_SET_TEXT: std::sync::OnceLock<fn(&str)> = std::sync::OnceLock::new();
pub fn install_ime_set_text(hook: fn(&str)) {
    let _ = IME_SET_TEXT.set(hook);
}
pub fn ime_set_text(text: &str) {
    if let Some(hook) = IME_SET_TEXT.get() {
        hook(text);
    }
}

static BEDROCK_BREAK_SYNC: AtomicBool = AtomicBool::new(false);
pub fn configure_bedrock_break_sync(enabled: bool) {
    BEDROCK_BREAK_SYNC.store(enabled, Ordering::Relaxed);
}
pub fn bedrock_break_sync() -> bool {
    BEDROCK_BREAK_SYNC.load(Ordering::Relaxed)
}

static OPEN_DOCUMENTS: std::sync::OnceLock<fn(&str) -> bool> = std::sync::OnceLock::new();
pub fn install_open_documents(hook: fn(&str) -> bool) {
    let _ = OPEN_DOCUMENTS.set(hook);
}
pub fn open_documents(id: &str) -> bool {
    OPEN_DOCUMENTS.get().is_some_and(|hook| hook(id))
}

static POLL_GAMEPADS: std::sync::OnceLock<fn()> = std::sync::OnceLock::new();
pub fn install_poll_gamepads(hook: fn()) {
    let _ = POLL_GAMEPADS.set(hook);
}
pub fn poll_gamepad_connections() {
    if let Some(hook) = POLL_GAMEPADS.get() {
        hook();
    }
}

#[derive(Clone, Copy)]
pub struct DiagnosticsHooks {
    pub summary: fn() -> String,
    pub export: fn() -> Result<String, String>,
}
static DIAGNOSTICS: std::sync::OnceLock<DiagnosticsHooks> = std::sync::OnceLock::new();
pub fn install_diagnostics(hooks: DiagnosticsHooks) {
    let _ = DIAGNOSTICS.set(hooks);
}
pub fn diagnostics_summary() -> String {
    DIAGNOSTICS
        .get()
        .map_or_else(|| "Diagnostics unavailable.".to_owned(), |h| (h.summary)())
}
pub fn diagnostics_export() -> Result<String, String> {
    DIAGNOSTICS
        .get()
        .ok_or_else(|| "Diagnostics unavailable.".to_owned())
        .and_then(|h| (h.export)())
}

static OPEN_URL: std::sync::OnceLock<fn(&str) -> bool> = std::sync::OnceLock::new();
pub fn install_open_url(hook: fn(&str) -> bool) {
    let _ = OPEN_URL.set(hook);
}
pub fn open_url(url: &str) -> bool {
    OPEN_URL.get().is_some_and(|hook| hook(url))
}

static GALLERY_SAVE: std::sync::OnceLock<fn(&std::path::Path) -> Result<(), String>> =
    std::sync::OnceLock::new();
pub fn install_gallery_save(hook: fn(&std::path::Path) -> Result<(), String>) {
    let _ = GALLERY_SAVE.set(hook);
}
pub fn gallery_save(path: &std::path::Path) -> Result<(), String> {
    GALLERY_SAVE
        .get()
        .ok_or_else(|| "Gallery save unavailable.".to_owned())
        .and_then(|hook| hook(path))
}

#[derive(Clone, Copy)]
pub struct VibrateHooks {
    pub vibrate: fn(crate::gamepad::Pulse),
    pub cancel: fn(),
}
static VIBRATE: std::sync::OnceLock<VibrateHooks> = std::sync::OnceLock::new();
pub fn install_vibrate(hooks: VibrateHooks) {
    let _ = VIBRATE.set(hooks);
}
pub fn vibrate(pulse: crate::gamepad::Pulse) {
    if let Some(h) = VIBRATE.get() {
        (h.vibrate)(pulse);
    }
}
pub fn cancel_vibration() {
    if let Some(h) = VIBRATE.get() {
        (h.cancel)();
    }
}

static GAME_FIRST_FRAME_SHOWN: AtomicBool = AtomicBool::new(false);
pub fn mark_game_first_frame() {
    GAME_FIRST_FRAME_SHOWN.store(true, Ordering::Release);
}
pub fn take_game_first_frame() -> bool {
    GAME_FIRST_FRAME_SHOWN.swap(false, Ordering::AcqRel)
}

static RETURN_TO_LAUNCHER: AtomicBool = AtomicBool::new(false);
pub fn return_to_launcher() {
    RETURN_TO_LAUNCHER.store(true, Ordering::Release);
}
pub fn take_launcher_return() -> bool {
    RETURN_TO_LAUNCHER.swap(false, Ordering::AcqRel)
}

static PHASE_HOOK: std::sync::OnceLock<fn(&str)> = std::sync::OnceLock::new();
pub fn set_phase_hook(hook: fn(&str)) {
    let _ = PHASE_HOOK.set(hook);
}
pub fn note_phase(phase: &str) {
    if let Some(hook) = PHASE_HOOK.get() {
        hook(phase);
    }
}

static CACHE_BUDGET_MIB: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
static DEVICE_MEMORY_MIB: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
pub const DEFAULT_CACHE_BUDGET_MIB: u32 = 80;
pub const MAX_CACHE_BUDGET_MIB: u32 = 1024;
pub const MAX_MESH_CACHE_BUDGET_MIB: u32 = 48;

pub fn configure_device_memory_mib(mib: u32) {
    DEVICE_MEMORY_MIB.store(mib, Ordering::Relaxed);
}
pub fn device_memory_mib() -> u32 {
    DEVICE_MEMORY_MIB.load(Ordering::Relaxed)
}
pub fn detect_and_configure_device_memory_mib() -> u32 {
    let current = DEVICE_MEMORY_MIB.load(Ordering::Relaxed);
    if current != 0 {
        return current;
    }
    if let Ok(meminfo) = std::fs::read_to_string("/proc/meminfo") {
        for line in meminfo.lines() {
            if let Some(rest) = line.strip_prefix("MemTotal:")
                && let Some(kib) = rest.split_whitespace().next().and_then(|v| v.parse::<u64>().ok())
                && kib > 0
            {
                let mib = (kib / 1024).min(u64::from(u32::MAX)) as u32;
                DEVICE_MEMORY_MIB.store(mib, Ordering::Relaxed);
                return mib;
            }
        }
    }
    0
}
pub fn recommended_cache_budget_mib(total_ram_mib: u32) -> u32 {
    if total_ram_mib == 0 {
        DEFAULT_CACHE_BUDGET_MIB
    } else if total_ram_mib <= 3072 {
        32
    } else if total_ram_mib <= 4608 {
        48
    } else if total_ram_mib <= 6656 {
        64
    } else {
        DEFAULT_CACHE_BUDGET_MIB
    }
}
pub fn configure_cache_budget(mib: u32) {
    CACHE_BUDGET_MIB.store(mib.min(MAX_CACHE_BUDGET_MIB), Ordering::Relaxed);
}
pub fn effective_cache_budget_mib(configured_mib: u32, device_ram_mib: u32) -> u32 {
    if configured_mib != 0 {
        let cap = if device_ram_mib == 0 {
            MAX_CACHE_BUDGET_MIB
        } else {
            (device_ram_mib / 8).clamp(32, MAX_CACHE_BUDGET_MIB)
        };
        configured_mib.clamp(32, cap)
    } else {
        recommended_cache_budget_mib(device_ram_mib)
    }
}
pub fn cache_budget_mib() -> u32 {
    effective_cache_budget_mib(
        CACHE_BUDGET_MIB.load(Ordering::Relaxed),
        DEVICE_MEMORY_MIB.load(Ordering::Relaxed),
    )
}
pub fn mesh_cache_budget() -> usize {
    let total = cache_budget_mib();
    ((total / 2).min(MAX_MESH_CACHE_BUDGET_MIB) as usize) << 20
}
pub fn sound_cache_budget() -> usize {
    let total = cache_budget_mib();
    let mesh = (total / 2).min(MAX_MESH_CACHE_BUDGET_MIB);
    ((total - mesh) as usize) << 20
}

#[cfg(test)]
mod tests;
