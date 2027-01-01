//! Android launcher entry point and TouchUi / TouchControls bridge for Horizon 26.4.1.
//! Wires:
//! - Draggable stone-bevel K / M / ... floating buttons, Appearance-themed Keyboard (104-key)
//!   and Mouse & Actions modals, dual opacity sliders, Manual/Auto-close, and Control Hub
//!   Launcher button (with confirmation dialog).
//! - Full multi-touch in-game controls (MCPE Joystick/D-pad & GoyControl HUD, all 3 modes:
//!   Crosshair, Tap, D-pad), Customize Controls HUD editor, Control Presets, all 11
//!   InGameMenuAction variants, camera look, hotbar tap, and top-right Back button.
//! - Bottom-right Chat Helper Bar (↑, ↓, Tab, ←, →, Paste) when Chat screen is open.
//! - Timed holdable K/M modal keys & mouse buttons, mouse.virtual.toggle, and hotbar scroll.
use super::*;
use crate::touch_ui::InGameMenuAction;
use std::collections::HashSet;
use std::path::Path;
use winit::event::{DeviceId, ElementState, MouseButton, MouseScrollDelta, Touch, TouchPhase};

pub use resource_tables::UiResources;

/// How long a tap on a holdable key/mouse button inside the K/M modal stays held in-world.
#[cfg(target_os = "android")]
const MODAL_HOLD_DURATION: Duration = Duration::from_millis(220);

/// Tracks live Android touch-control keys, mouse buttons, and timed K/M modal holds so
/// every press receives a matching release and never leaves a key stuck.
#[cfg(target_os = "android")]
#[derive(Default)]
pub(in crate::game) struct AndroidTouchHeld {
    /// Active menu/UI pointer touch id (when forwarding touches to Minecraft menus).
    ui_touch: Option<u64>,
    /// Universal vertical touch scroll state `(touch_id, start_y, last_y, scrolling)`.
    ui_scroll: Option<(u64, f32, f32, bool)>,
    /// Starting X of active UI touch to distinguish horizontal slider drags from vertical scrolls.
    ui_start_x: f32,
    /// Snapshot of screen identity at `TouchPhase::Started` so taps opening a new screen never auto-pop the OSK.
    ui_screen_mark: u64,
    /// Whether `TouchPhase::Started` landed inside a focused/clickable text field.
    ui_down_on_text_field: bool,
    /// Whether `ui_scroll` was cancelled mid-gesture by a native drag (prevents phantom clicks on `Ended`).
    ui_drag_consumed: bool,
    /// Zero-alloc bitmask of currently held touch pad keys (W,A,S,D,Space,Shift,Ctrl).
    pad_mask: u8,
    /// Game tick when each pad bit was pressed (for 20 Hz late-release deferral so <50 ms taps never drop).
    pad_pressed_at: [Option<u64>; 7],
    /// Bitmask of pad keys whose release is deferred to the next game tick.
    pad_late_releases: u8,
    /// Deferred right-click release tick for multiplayer tap-use so the server receives the press.
    pad_use_release_at_tick: Option<u64>,
    /// Rate-limit tracker for contextual raycast (`touch_context_use`) so 240 Hz moves never spam raycasts.
    touch_context_tick: u64,
    touch_context_slot: usize,
    /// Touch IDs currently owned by Inventory Walk controls so they always release cleanly.
    inv_walk_fingers: HashSet<u64>,
    /// Keys currently held by the on-screen touch controls (kept for clear/release compatibility).
    pad_keys: HashSet<KeyCode>,
    /// Whether the on-screen touch Attack / Use buttons are currently held.
    pad_attack: bool,
    pad_use: bool,
    /// Holdable keys tapped from the K/M modal, with release deadline.
    modal_keys: Vec<(KeyCode, Instant)>,
    /// Mouse buttons tapped from the K/M modal in-world, with release deadline.
    modal_mouse: Vec<(MouseButton, Instant)>,
    /// Keys persistently latched ON via Hold mode in K/M modals (multi-key combos like F3+G).
    latched_keys: HashSet<KeyCode>,
    /// Mouse buttons persistently latched ON via Hold mode in M modal (long-press LMB/RMB).
    latched_mouse: HashSet<MouseButton>,
    /// Toggle-latched Sneak/Sprint from the K/M modal.
    modal_sneak: bool,
    modal_sprint: bool,
    /// One-shot Shift toggle inside the K modal when typing uppercase/symbols in non-Hold mode.
    modal_shift_once: bool,
    /// Persistent world tap aim kept alive until the queued click/use is executed by the game.
    pub(in crate::game) touch_aim: Option<[f32; 2]>,
    /// Starling-style Skin Customization (`Page::Skin`) UI state.
    skin_tab_capes: bool,
    skin_auto_rotate: bool,
    skin_ely_enabled: bool,
    skin_scroll: f32,
    skin_scroll_touch: Option<(u64, f32, f32, bool)>,
    skin_model_slim: bool,
    skin_selected: Option<String>,
    skin_cape_mode: u8,
    skin_cape_selected: Option<String>,
    skin_saved_files: Vec<String>,
    skin_saved_loaded: bool,
    skin_prefs_loaded: bool,
    skin_status: Option<String>,
    skin_saved_label: String,
    skin_yaw: f32,
    skin_yaw_drag: Option<(u64, f32)>,
    skin_last_frame: Option<Instant>,
    title_yaw: f32,
    title_yaw_drag: Option<(u64, f32)>,
    title_yaw_initialized: bool,
    /// Clean-room universal touch-slots state for `Screen::Inventory | Screen::Creative`.
    slot_touch_down: Option<(u64, [f32; 2], winit::dpi::PhysicalPosition<f64>, Option<usize>, bool, Instant, bool, bool)>,
    slot_touch_picked: Option<(usize, bool, Instant)>,
    slot_touch_spread: Option<(u64, Vec<usize>)>,
    slot_touch_slides: Vec<(horizon_client::items::ItemStack, usize, usize, Instant)>,
    slot_touch_turn: Option<(u64, f32)>,
    pub(in crate::game) slot_touch_spin: f32,
    /// Tracks active Starling Split Creative touch gesture: (id, start_gui, catalog_idx, stack, lifted, on_right, splitting).
    creative_gesture: Option<(u64, [f32; 2], Option<usize>, Option<horizon_client::items::ItemStack>, bool, bool, bool)>,
    creative_gesture_started: Option<Instant>,
    creative_gesture_half: bool,
    creative_selected_right: Option<usize>,
    creative_selected_right_half: bool,
    creative_last_right_tap: Option<(usize, Instant)>,
    creative_right_slides: Vec<(horizon_client::items::ItemStack, usize, usize, Instant)>,
    /// Tracks direct vertical swipe scrolling inside the Creative catalog grid: (id, start_y, last_y).
    creative_catalog_scroll: Option<(u64, f32, f32)>,
    /// Cached FPS & SmartF3 strings updated ~4Hz to eliminate per-frame format!() allocations.
    cached_fps_text: String,
    cached_f3_l1: String,
    cached_f3_l2: String,
    cached_f3_l3: String,
    cached_f3_l4: String,
    cached_hud_at: Option<Instant>,
    /// PR #75 edge tracker to clear ground crouch toggle on entering flight/water/riding.
    was_vertical_or_mount: bool,
    /// Last applied `PadState` movement flags (for releasing cleanly).
    was_in_menu: bool,
    /// Deferred settings save flag (flushed on slider release or discrete button tap).
    dirty_save: bool,
}

#[cfg(target_os = "android")]
const CHAT_HELPER_BUTTONS: [(&str, Option<KeyCode>); 6] = [
    ("↑", Some(KeyCode::ArrowUp)),
    ("↓", Some(KeyCode::ArrowDown)),
    ("Tab", Some(KeyCode::Tab)),
    ("←", Some(KeyCode::ArrowLeft)),
    ("→", Some(KeyCode::ArrowRight)),
    ("Paste", None),
];

#[cfg(target_os = "android")]
fn chat_helper_rects(w: f32, h: f32) -> [([f32; 4], &'static str, Option<KeyCode>); 6] {
    let bh = 22.0;
    let gap = 3.0;
    let widths = [24.0, 24.0, 32.0, 24.0, 24.0, 28.0];
    let total_w: f32 = widths.iter().sum::<f32>() + gap * (widths.len() - 1) as f32;
    let mut x = (w - total_w - 4.0).max(4.0);
    // Flush directly above the vanilla chat input bar (y = h - 14..h - 2).
    let y = (h - 14.0 - bh - 3.0).max(4.0);
    std::array::from_fn(|i| {
        let bw = widths[i];
        let r = [x, y, bw, bh];
        x += bw + gap;
        (r, CHAT_HELPER_BUTTONS[i].0, CHAT_HELPER_BUTTONS[i].1)
    })
}

/// Opens the `wgpu 31` loading renderer for the Android launcher UI.
pub fn loading_renderer(
    window: Arc<Window>,
    offscreen: bool,
    atlas: Option<&horizon_client::hud::HudAtlas>,
    panorama: Option<&Arc<horizon_client::gfx::panorama::Faces>>,
    previous: Option<&Renderer>,
    api: horizon_client::graphics::GraphicsApi,
) -> Result<Renderer> {
    loading_window::loading_renderer(
        window.into(),
        offscreen,
        atlas,
        panorama,
        previous,
        api,
        false,
        horizon_client::graphics::RayTracingMode::Off,
    )
}

/// Installs the bounded static-string interner required by `mod_api::wire::intern`
/// (used by `sulfur_cube_archetype` and other 26.4.1 registries).
fn ensure_android_resource_access() {
    use mod_api::wire::{MAX_STATIC_STRING_BYTES, MAX_STATIC_STRINGS, ResourceAccess, WireError};
    fn intern(value: &str) -> std::result::Result<&'static str, WireError> {
        use std::{
            collections::HashSet,
            sync::{Mutex, OnceLock},
        };
        static STRINGS: OnceLock<Mutex<HashSet<&'static str>>> = OnceLock::new();
        if value.len() > MAX_STATIC_STRING_BYTES {
            return Err(WireError::Invalid("static string too long"));
        }
        let mut strings = STRINGS
            .get_or_init(|| Mutex::new(HashSet::new()))
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(&existing) = strings.get(value) {
            return Ok(existing);
        }
        if strings.len() >= MAX_STATIC_STRINGS {
            return Err(WireError::Invalid("too many static strings"));
        }
        let leaked = Box::leak(value.to_owned().into_boxed_str());
        strings.insert(leaked);
        Ok(leaked)
    }
    let _ = mod_api::wire::install_resource_access(ResourceAccess {
        intern,
        store: |_| Err(WireError::Invalid("no resource context")),
        load: |_, _| Err(WireError::Invalid("no resource context")),
        refused: |_| {},
    });
}

/// Builds a `horizon` 26.4.1 `ApplicationHandler` (`App::Loading`) for Android `Launcher`.
pub fn android_game(arguments: Vec<String>) -> Result<Box<dyn ApplicationHandler>> {
    ensure_android_resource_access();
    let cwd = std::env::current_dir()?;
    let launch = LaunchArguments::parse(arguments.into_iter(), &cwd, &cwd, None)?;
    let mut options = Options::validate(launch)?.ok_or("missing Android launch options")?;
    options.offscreen = false;
    horizon_client::spans::enable(options.spikes.is_some());
    let settings = Settings::load(&Game::options_path());
    let vanilla_root = options.resources.clone();
    let started = Instant::now();
    let progress = Progress::new();
    horizon_client::gfx::expect_adapter();
    let (receiver, loader) = startup_menu::spawn_loader(
        &options,
        &settings,
        mods::LoadRole::startup(options.execution_role),
        &vanilla_root,
        started,
        &progress,
    )?;
    let menu = startup_menu::StartupMenu::new(&options, None)?;
    let loading = Loading {
        window: None,
        renderer: None,
        boot: horizon_client::hud::HudAtlas::boot(),
        gui: None,
        settings,
        fullscreen: horizon_client::window::FullscreenState::new(false),
        video_modes: Default::default(),
        options: Some(options),
        vanilla_root,
        pack_error: None,
        started,
        panorama_rotation: Default::default(),
        progress,
        receiver,
        loaded: None,
        delivered: false,
        handle: Some(loader),
        shown: false,
        ui_at: None,
        title_drawn: false,
        menu,
        device_recoveries: 0,
        error: None,
    };
    Ok(Box::new(App::Loading(Box::new(loading))))
}

#[cfg(not(target_os = "android"))]
impl Game<'_> {
    pub(super) fn android_suppress_crosshair(&self) -> bool {
        false
    }
}

#[cfg(target_os = "android")]
impl Game<'_> {
    pub(super) fn android_suppress_crosshair(&self) -> bool {
        !self.android_touch_controls.crosshair()
            && !self.android_touch_controls.projectile_crosshair
            && !self.pad.in_use
            && !self.android_touch_ui.virtual_mouse
    }

    fn android_focused_initial_text(&mut self) -> String {
        if self.dialog_open()
            && let Some(v) = self.dialog_focused_value()
        {
            return v;
        }
        if let Some(edit) = self.sign_edit.as_ref() {
            return edit.value();
        }
        if let Some(super::books::BookScreen::Edit {
            signing,
            title_edit,
            page_edit,
            ..
        }) = self.book.as_ref()
        {
            return if *signing {
                title_edit.value.clone()
            } else {
                page_edit.value.clone()
            };
        }
        if self.screen == Screen::BlockEditor
            && let Some(v) = self.block_editor.as_mut().and_then(|s| s.focused_value())
        {
            return v;
        }
        if self.screen == Screen::WorldOptions
            && let Some(v) = self.world_options_focused_value()
        {
            return v;
        }
        if let Some(edit) = self.focused_text_edit(None) {
            return edit.value;
        }
        if self.screen == Screen::Options {
            if let Some(v) = self.ui.options.focused_text_value() {
                return v;
            }
        }
        String::new()
    }

    fn android_set_toggle_key(&mut self, key: KeyCode, down: bool) {
        let slot = match key {
            KeyCode::ShiftLeft | KeyCode::ShiftRight => Some(0usize),
            KeyCode::ControlLeft | KeyCode::ControlRight => Some(1usize),
            _ => None,
        };
        if let Some(slot) = slot {
            let canonical = if slot == 0 {
                KeyCode::ShiftLeft
            } else {
                KeyCode::ControlLeft
            };
            self.toggles.0[slot].set_down(down, false);
            if down {
                self.keys.press(canonical, Source::Pad);
            } else {
                self.keys.release(&canonical, Source::Pad);
            }
            if slot == 0 && let Some(player) = &mut self.player {
                player.shift_key_down = down || self.keys.raw(&canonical);
            }
            if slot == 1 && !down && !self.keys.raw(&canonical) && let Some(player) = &mut self.player {
                player.sprinting = false;
            }
            return;
        }
        let _ = self.mapped_key(key, down, false, key, Source::Pad);
    }

    pub(super) fn android_surface_size(&self) -> [u32; 2] {
        self.renderer
            .as_ref()
            .filter(|r| r.config.width > 0 && r.config.height > 0)
            .map(|r| [r.config.width, r.config.height])
            .or_else(|| {
                self.window.as_ref().map(|w| {
                    let s = w.inner_size();
                    [s.width.max(1), s.height.max(1)]
                })
            })
            .unwrap_or([1280, 720])
    }

    fn android_gui_batch(&self) -> HudBatch {
        HudBatch::new(self.android_surface_size(), self.settings.gui_scale_inputs())
    }

    fn android_sync_pointer(&mut self) {
        let in_menu = self.pad_in_menu();
        let show = self.android_touch_controls.settings.virtual_mouse_enabled
            && !self.android_touch_ui.pointer_off
            && (in_menu || self.android_touch_ui.goy_in_game_mouse);
        self.android_touch_ui.virtual_mouse = show;
        self.android_touch_ui.goy_mode = self.android_touch_controls.settings.control_style
            == horizon_client_render::android_touch::ControlStyle::GoyControl;
    }

    fn android_release_pad_inputs(&mut self) {
        let keys: Vec<KeyCode> = self.android_touch_held.pad_keys.drain().collect();
        for key in keys {
            self.android_set_toggle_key(key, false);
        }
        if self.android_touch_held.pad_attack {
            self.android_touch_held.pad_attack = false;
            let _ = self.play_mouse(MouseButton::Left, false);
        }
        if self.android_touch_held.pad_use {
            self.android_touch_held.pad_use = false;
            let _ = self.play_mouse(MouseButton::Right, false);
        }
        self.android_touch_held.pad_mask = 0;
        self.android_touch_held.pad_pressed_at = [None; 7];
        self.android_touch_held.pad_late_releases = 0;
        self.android_touch_held.pad_use_release_at_tick = None;
        self.android_touch_held.inv_walk_fingers.clear();
        self.android_touch_held.touch_aim = None;
        self.android_touch_controls.clear();
    }

    fn android_release_modal_holds(&mut self, force_all: bool) {
        let clear_latches =
            force_all || std::mem::take(&mut self.android_touch_ui.pending_clear_latches);
        let now = Instant::now();
        let modal_keys = std::mem::take(&mut self.android_touch_held.modal_keys);
        let mut keep_keys = Vec::new();
        for (key, until) in modal_keys {
            if !clear_latches && now < until {
                keep_keys.push((key, until));
            } else if !self.android_touch_held.latched_keys.contains(&key) {
                let _ = self.mapped_key(key, false, false, key, Source::Pad);
            }
        }
        self.android_touch_held.modal_keys = keep_keys;

        let modal_mouse = std::mem::take(&mut self.android_touch_held.modal_mouse);
        let mut keep_mouse = Vec::new();
        for (btn, until) in modal_mouse {
            if !clear_latches && now < until {
                keep_mouse.push((btn, until));
            } else if !self.android_touch_held.latched_mouse.contains(&btn) {
                let _ = self.play_mouse(btn, false);
            }
        }
        self.android_touch_held.modal_mouse = keep_mouse;

        if clear_latches {
            // Reset modal key latches ONLY — keep `modal_hold` toggle, active Sneak/Sprint toggles,
            // toggled game effects (F3, F3+G), and any physical hardware keyboard holds intact.
            let latched_k: Vec<KeyCode> = self.android_touch_held.latched_keys.drain().collect();
            for key in latched_k {
                if matches!(key, KeyCode::ShiftLeft | KeyCode::ShiftRight)
                    && self.android_touch_held.modal_sneak
                {
                    continue;
                }
                if matches!(key, KeyCode::ControlLeft | KeyCode::ControlRight)
                    && self.android_touch_held.modal_sprint
                {
                    continue;
                }
                if matches!(
                    key,
                    KeyCode::F3
                        | KeyCode::KeyA
                        | KeyCode::KeyB
                        | KeyCode::KeyC
                        | KeyCode::KeyD
                        | KeyCode::KeyF
                        | KeyCode::KeyG
                        | KeyCode::KeyH
                        | KeyCode::KeyI
                        | KeyCode::KeyN
                        | KeyCode::KeyP
                        | KeyCode::KeyQ
                        | KeyCode::KeyS
                        | KeyCode::KeyT
                        | KeyCode::KeyV
                ) {
                    let _ = self.debug_key(key, horizon_client::debug_keys::KeyAction::Release);
                }
                self.android_set_toggle_key(key, false);
            }
            let latched_m: Vec<MouseButton> =
                self.android_touch_held.latched_mouse.drain().collect();
            for btn in latched_m {
                let _ = self.play_mouse(btn, false);
            }
            self.android_touch_ui.latched_modal_tokens.clear();
            self.android_touch_held.modal_shift_once = false;
            if force_all {
                if self.android_touch_held.modal_sneak {
                    self.android_touch_held.modal_sneak = false;
                    self.android_set_toggle_key(KeyCode::ShiftLeft, false);
                }
                if self.android_touch_held.modal_sprint {
                    self.android_touch_held.modal_sprint = false;
                    self.android_set_toggle_key(KeyCode::ControlLeft, false);
                }
            }
        }
    }

    fn android_sync_pad_state(&mut self) {
        use horizon_client_input::gamepad::Button;
        // Consume top-bar center action requests (Debug, Chat, Settings, Perspective).
        let chat_req = std::mem::take(&mut self.android_touch_controls.chat_requested);
        let settings_req = std::mem::take(&mut self.android_touch_controls.settings_requested);
        let debug_req = std::mem::take(&mut self.android_touch_controls.debug_requested);
        let perspective_req = std::mem::take(&mut self.android_touch_controls.perspective_requested);
        if debug_req {
            let _ = self.debug_key(KeyCode::F3, horizon_client::debug_keys::KeyAction::Press);
            let _ = self.debug_key(KeyCode::F3, horizon_client::debug_keys::KeyAction::Release);
        }
        if perspective_req {
            let _ = self.key_pressed(KeyCode::F5, KeyCode::F5);
        }
        if settings_req {
            self.open_options_at(false, horizon_client_render::options_ui::Page::Main);
            return;
        }
        if chat_req {
            self.open_chat_method("");
            if !(self.android_touch_ui.modal_pin
                && matches!(
                    self.android_touch_ui.custom_input_picker,
                    horizon_client_render::android_touch::PickerStep::Keyboard { .. }
                ))
            {
                let initial = self.android_focused_initial_text();
                horizon_client_render::android_runtime::ime_show(&initial);
                self.ime_allowed = true;
            }
            return;
        }
        // Drain queued custom / Offhand touch events (supporting both press and release).
        let custom_events = self.android_touch_controls.take_custom_events();
        for (tok, down) in custom_events {
            if tok == "action:key.swapOffhand" || tok == "key.swapOffhand" {
                if down {
                    let _ = self.key_pressed(KeyCode::KeyF, KeyCode::KeyF);
                }
            } else {
                self.android_custom_hud_event_no_loop(&tok, down);
            }
        }

        let inv_walk = self.android_touch_controls.settings.inventory_controls
            && matches!(self.screen, Screen::Inventory | Screen::Creative)
            && self.player.is_some();
        if (self.pad_in_menu() && !inv_walk)
            || self.player.is_none()
            || self.android_touch_controls.editor.is_some()
        {
            if !self.android_touch_held.pad_keys.is_empty()
                || self.android_touch_held.pad_attack
                || self.android_touch_held.pad_use
                || self.android_touch_held.pad_late_releases != 0
                || self.android_touch_held.pad_use_release_at_tick.is_some()
            {
                self.android_release_pad_inputs();
            }
            return;
        }
        let mut state = self.android_touch_controls.poll_state();
        const PAD_MAP: [(usize, u8, KeyCode); 7] = [
            (0, 1 << 0, KeyCode::KeyW),
            (1, 1 << 1, KeyCode::KeyS),
            (2, 1 << 2, KeyCode::KeyA),
            (3, 1 << 3, KeyCode::KeyD),
            (4, 1 << 4, KeyCode::Space),
            (5, 1 << 5, KeyCode::ShiftLeft),
            (6, 1 << 6, KeyCode::ControlLeft),
        ];
        let mut desired: u8 = 0;
        let [lx, ly] = state.left;
        if ly > 0.30 {
            desired |= 1 << 0;
        }
        if ly < -0.30 {
            desired |= 1 << 1;
        }
        if lx < -0.30 {
            desired |= 1 << 2;
        }
        if lx > 0.30 {
            desired |= 1 << 3;
        }
        if state.held(Button::South) {
            desired |= 1 << 4;
        }
        if state.held(Button::RightStick)
            || self.android_touch_held.modal_sneak
            || self.android_touch_held.latched_keys.contains(&KeyCode::ShiftLeft)
            || self.android_touch_held.latched_keys.contains(&KeyCode::ShiftRight)
        {
            desired |= 1 << 5;
        }
        if state.held(Button::LeftStick)
            || self.android_touch_held.modal_sprint
            || self.android_touch_held.latched_keys.contains(&KeyCode::ControlLeft)
            || self.android_touch_held.latched_keys.contains(&KeyCode::ControlRight)
        {
            desired |= 1 << 6;
        }
        if !inv_walk && state.held(Button::North) {
            self.android_release_pad_inputs();
            if self.open_inventory() {
                self.audio.play_button_click();
            }
            return;
        }
        if !inv_walk && state.held(Button::Start) {
            self.android_release_pad_inputs();
            let _ = self.open_pause_screen();
            return;
        }

        // Flush deferred same-tick releases once the 20Hz game tick advances (matching Horizon-Android pad.rs:394-434).
        let ticking = self.title.is_none() && self.screen == Screen::Playing && !self.pause;
        let pending_late = self.android_touch_held.pad_late_releases;
        if pending_late != 0 {
            for (idx, bit, key) in PAD_MAP {
                if (pending_late & bit) != 0
                    && (!ticking || self.android_touch_held.pad_pressed_at[idx] != Some(self.ticks))
                {
                    self.android_touch_held.pad_late_releases &= !bit;
                    if (desired & bit) == 0 {
                        self.android_touch_held.pad_keys.remove(&key);
                        self.android_set_toggle_key(key, false);
                    }
                }
            }
        }

        let prev = self.android_touch_held.pad_mask;
        let released = prev & !desired;
        let pressed = desired & !prev;
        if released != 0 {
            for (idx, bit, key) in PAD_MAP {
                if (released & bit) != 0 {
                    if ticking && self.android_touch_held.pad_pressed_at[idx] == Some(self.ticks) {
                        self.android_touch_held.pad_late_releases |= bit;
                    } else {
                        self.android_touch_held.pad_keys.remove(&key);
                        self.android_set_toggle_key(key, false);
                    }
                }
            }
        }
        if pressed != 0 {
            for (idx, bit, key) in PAD_MAP {
                if (pressed & bit) != 0 {
                    if (self.android_touch_held.pad_late_releases & bit) != 0 {
                        self.android_touch_held.pad_late_releases &= !bit;
                        self.android_set_toggle_key(key, false);
                    }
                    self.android_touch_held.pad_pressed_at[idx] = Some(self.ticks);
                    self.android_touch_held.pad_keys.insert(key);
                    self.android_set_toggle_key(key, true);
                }
            }
        }
        self.android_touch_held.pad_mask = desired;
        // Re-assert Sneak/Sprint if `sync_toggle` or focus updates cleared `self.keys` while the button is still held.
        if (desired & (1 << 5)) != 0 && !self.keys.raw(&KeyCode::ShiftLeft) {
            self.android_set_toggle_key(KeyCode::ShiftLeft, true);
        }
        if (desired & (1 << 6)) != 0 && !self.keys.raw(&KeyCode::ControlLeft) {
            self.android_set_toggle_key(KeyCode::ControlLeft, true);
        }

        if inv_walk {
            return;
        }

        // Touch Shield (explicit Shield button OR Sneak-to-Shield when shield_button == false).
        let touch_shield = !self.pad_in_menu()
            && self.android_touch_controls.shield_available
            && if self.android_touch_controls.settings.shield_button {
                self.android_touch_controls.shield_held()
            } else {
                self.android_touch_controls.sneaking || state.held(Button::RightStick)
            };
        if touch_shield {
            state.triggers[0] = 1.0;
        }

        // Crosshair mode without crosshair_gestures always aims at screen center [0.5, 0.5].
        let allow_touch_aim = !self.android_touch_controls.crosshair()
            || self.android_touch_controls.settings.crosshair_gestures;
        if allow_touch_aim {
            if let Some(point) = self.android_touch_controls.aim {
                self.android_touch_held.touch_aim = Some(point);
            }
        } else {
            self.android_touch_held.touch_aim = None;
        }

        // Contextual hold-use latch: eating, drawing bow/crossbow, drinking potion, feeding/milking mobs, etc.
        if self.android_touch_controls.aim.is_some()
            && self.android_touch_controls.holding
            && (self.android_touch_controls.holding_use
                || self.android_touch_item_held_use()
                || self.android_touch_entity_accepts_use())
        {
            state.triggers = [1.0, 0.0];
            self.android_touch_controls.latch_use();
        }

        // Flush deferred multiplayer tap right-click release once the game tick advances.
        if let Some(at_tick) = self.android_touch_held.pad_use_release_at_tick
            && (!ticking || at_tick != self.ticks)
        {
            self.android_touch_held.pad_use_release_at_tick = None;
            if state.triggers[0] <= 0.5
                && !self
                    .android_touch_held
                    .latched_mouse
                    .contains(&MouseButton::Right)
            {
                self.android_touch_held.pad_use = false;
                let _ = self.play_mouse(MouseButton::Right, false);
            }
        }

        let want_attack = state.triggers[1] > 0.5
            || self
                .android_touch_held
                .latched_mouse
                .contains(&MouseButton::Left);
        let want_use = state.triggers[0] > 0.5
            || self
                .android_touch_held
                .latched_mouse
                .contains(&MouseButton::Right)
            || self.android_touch_held.pad_use_release_at_tick.is_some();
        if want_attack != self.android_touch_held.pad_attack {
            self.android_touch_held.pad_attack = want_attack;
            let _ = self.play_mouse(MouseButton::Left, want_attack);
        }
        if want_use != self.android_touch_held.pad_use {
            self.android_touch_held.pad_use = want_use;
            let _ = self.play_mouse(MouseButton::Right, want_use);
        }

        // Short world tap (Tap-to-Interact / D-Pad Tap modes):
        // Resolve synchronously while `self.android_touch_held.touch_aim` points at the tapped spot.
        let mut fired_tap = false;
        if let Some(held_use) = self.android_touch_controls.take_tap() {
            fired_tap = true;
            if self.android_touch_ui.goy_in_game_mouse
                && self.android_touch_ui.virtual_mouse
                && self.screen == Screen::Playing
            {
                if self.remote.is_some() {
                    self.remote_start_attack();
                } else {
                    self.attack();
                }
            } else if self.entity_targeted()
                && self.using.is_none()
                && !self.android_touch_entity_accepts_use()
                && self.screen == Screen::Playing
            {
                if self.remote.is_some() {
                    self.remote_start_attack();
                } else {
                    self.attack();
                }
            } else if (!held_use || self.android_touch_context_use())
                && self.screen == Screen::Playing
            {
                if self.remote.is_some() {
                    // Defer release to next tick so multiplayer right-click is never dropped.
                    self.android_touch_held.pad_use = true;
                    self.android_touch_held.pad_use_release_at_tick = Some(self.ticks);
                    let _ = self.play_mouse(MouseButton::Right, true);
                } else {
                    let _ = self.use_item();
                    self.android_touch_held.touch_aim = None;
                }
            }
        }
        if !fired_tap
            && !want_attack
            && !want_use
            && self.android_touch_controls.aim.is_none()
            && self.android_touch_held.pad_use_release_at_tick.is_none()
        {
            self.android_touch_held.touch_aim = None;
        }
    }

    fn android_custom_hud_event_no_loop(&mut self, token: &str, down: bool) {
        let resolved = token
            .strip_prefix("action:")
            .map_or(token, |m| horizon_client::keybinds::KeyBinds::default_of(m));
        if let Some(btn) = horizon_client::keybinds::mouse_button(resolved) {
            let _ = self.play_mouse(btn, down);
        } else if let Some(key) = horizon_client::keybinds::key_code(resolved) {
            if down {
                self.physical_keys.insert(key);
                let _ = self.debug_key(key, horizon_client::debug_keys::KeyAction::Press);
                if !self.pad_in_menu() && self.player.is_some() {
                    self.android_set_toggle_key(key, true);
                } else {
                    let _ = self.key_pressed(key, key);
                }
            } else {
                self.physical_keys.remove(&key);
                let _ = self.debug_key(key, horizon_client::debug_keys::KeyAction::Release);
                if !self.pad_in_menu() && self.player.is_some() {
                    self.android_set_toggle_key(key, false);
                }
            }
        }
    }

    fn android_current_mining_progress(&self) -> f32 {
        self.mining
            .as_ref()
            .map_or(0.0, |m| m.progress.clamp(0.0, 1.0))
    }

    /// Whether the Android overlay / HUD needs fresh frames every redraw.
    /// Keeps Horizon's HUD vertex cache (`reuse_hud()`) active during steady gameplay.
    pub(super) fn android_touch_busy(&self) -> bool {
        self.android_touch_controls.editor.is_some()
            || self.android_touch_ui.preset_dialog.is_some()
            || self.android_touch_ui.floating_menu
            || self.android_touch_ui.confirm_launcher_open
            || self.android_touch_ui.presets_modal_open
            || self.android_touch_ui.custom_input_picker
                != horizon_client_render::android_touch::PickerStep::None
            || self.android_touch_ui.floating_drag.is_some()
            || self.android_touch_ui.floating_k_drag.is_some()
            || self.android_touch_ui.floating_m_drag.is_some()
            || self.android_touch_ui.custom_kb_drag.is_some()
            || self.android_touch_ui.active_modal_token().is_some()
            || !self.android_touch_held.pad_keys.is_empty()
            || self.android_touch_held.pad_late_releases != 0
            || self.android_touch_held.pad_use_release_at_tick.is_some()
            || self.android_touch_held.pad_attack
            || self.android_touch_held.pad_use
            || self.android_touch_controls.holding
            || self.android_touch_controls.pointer().is_some()
            || self.mining.is_some()
            || self.android_touch_held.slot_touch_down.is_some()
            || !self.android_touch_held.slot_touch_slides.is_empty()
            || self.android_touch_held.creative_gesture.is_some()
            || !self.android_touch_held.creative_right_slides.is_empty()
            || (self.screen == Screen::Chat && self.title.is_none())
    }

    /// Pumps edits from Android's soft keyboard (IME) into the focused Minecraft text field
    /// (and preset/editor label fields when the HUD Layout Editor or Save Preset dialog is open).
    pub(super) fn android_poll_ime(&mut self) {
        if let Some(ed) = self.android_touch_controls.editor.as_mut()
            && std::mem::take(&mut ed.keyboard_request)
        {
            let text = if ed.editing_button_label {
                ed.button_label_input.clone()
            } else if ed.editing_save_desc {
                ed.save_desc_input.clone()
            } else {
                ed.save_name_input.clone()
            };
            horizon_client_render::android_runtime::ime_show(&text);
            self.ime_allowed = true;
        }
        for event in horizon_client_render::android_runtime::ime_poll() {
            if self.android_touch_controls.editor.is_some()
                || self.android_touch_ui.preset_dialog.is_some()
            {
                use horizon_client::android_osk::Output;
                let out = match &event {
                    horizon_client_render::android_runtime::ImeEvent::Text(t) => {
                        Output::Text(t.clone())
                    }
                    horizon_client_render::android_runtime::ImeEvent::Backspace => {
                        Output::Backspace
                    }
                    horizon_client_render::android_runtime::ImeEvent::Enter => Output::Enter,
                    horizon_client_render::android_runtime::ImeEvent::Close => Output::Close,
                };
                let handled = (self.android_touch_controls.editor.is_some()
                    && crate::touch_ui::apply_editor_button_label_output(
                        &mut self.android_touch_controls,
                        &out,
                    ))
                    || crate::touch_ui::apply_editor_or_preset_output(
                        self.android_touch_controls.editor.as_mut(),
                        self.android_touch_ui.preset_dialog.as_mut(),
                        &out,
                    );
                if handled {
                    if crate::touch_ui::output_dismisses(&out) {
                        horizon_client_render::android_runtime::ime_hide();
                        self.ime_allowed = false;
                    }
                    continue;
                }
            }
            match event {
                horizon_client_render::android_runtime::ImeEvent::Backspace => {
                    if self.text_field_focused() {
                        let _ = self.text_entry(super::text_entry::TextEntry::Backspace);
                    }
                }
                horizon_client_render::android_runtime::ImeEvent::Enter => {
                    if self.text_field_focused() {
                        let _ = self.text_entry(super::text_entry::TextEntry::Enter);
                    }
                }
                horizon_client_render::android_runtime::ImeEvent::Text(text) => {
                    if self.text_field_focused() {
                        self.ime_commit(&text);
                    }
                }
                horizon_client_render::android_runtime::ImeEvent::Close => {
                    self.ime_allowed = false;
                }
            }
        }
    }

    /// Runs every frame from `RedrawRequested` to advance timed K/M holds, sync touch-control
    /// inputs into `Game`, and flush deferred settings writes.
    pub(super) fn android_tick_touch(&mut self, _event_loop: &dyn event_loop::EventLoopCtl) {
        let in_menu = self.pad_in_menu();
        if !matches!(self.screen, Screen::Inventory | Screen::Creative)
            && self.android_touch_controls.inventory_shift
        {
            self.android_touch_controls.inventory_shift = false;
            self.press_modifier_key(KeyCode::ShiftLeft, false);
        }
        if in_menu && !self.android_touch_held.was_in_menu {
            self.android_release_pad_inputs();
            self.android_clear_gestures();
        } else if !in_menu && self.android_touch_held.was_in_menu {
            self.android_clear_gestures();
        }
        self.android_touch_held.was_in_menu = in_menu;
        self.android_slot_touch_frame();
        self.android_sync_touch_context();
        self.android_release_modal_holds(false);
        self.android_sync_pad_state();
        if self.android_touch_held.dirty_save
            && !self.android_touch_ui.keyboard_modal_opacity_dragging
            && !self.android_touch_ui.mouse_modal_opacity_dragging
            && !self.android_touch_ui.floating_buttons_opacity_dragging
            && !self.android_touch_ui.sensitivity_dragging
            && !self.android_touch_ui.mouse_speed_dragging
            && !self.android_touch_ui.pointer_size_dragging
            && !self.android_touch_ui.gyro_sensitivity_dragging
            && !self.android_touch_ui.button_scale_dragging
        {
            self.android_touch_held.dirty_save = false;
            let _ = self.android_touch_controls.settings.save();
        }
    }

    /// Clears transient touch drag/gesture states on screen transitions, close, or OS suspend.
    pub(super) fn android_clear_gestures(&mut self) {
        self.android_touch_held.creative_gesture = None;
        self.android_touch_held.creative_gesture_started = None;
        self.android_touch_held.creative_gesture_half = false;
        self.android_touch_held.creative_selected_right = None;
        self.android_touch_held.creative_selected_right_half = false;
        self.android_touch_held.creative_last_right_tap = None;
        self.android_touch_held.creative_right_slides.clear();
        self.android_touch_held.creative_catalog_scroll = None;
        self.android_touch_held.slot_touch_down = None;
        self.android_touch_held.slot_touch_picked = None;
        self.android_touch_held.slot_touch_spread = None;
        self.android_touch_held.slot_touch_turn = None;
        self.android_touch_held.skin_yaw_drag = None;
        self.android_touch_held.title_yaw_drag = None;
        self.creative_screen.release();
        Self::android_creative_clear_selection();
        // Never wipe `self.carried = None` here: Survival/server containers own returning or dropping carried stacks.
    }

    pub(in crate::game) fn android_creative_selected_right(&self) -> (Option<usize>, bool) {
        (
            self.android_touch_held.creative_selected_right,
            self.android_touch_held.creative_selected_right_half,
        )
    }

    pub(in crate::game) fn android_creative_hold_preview(&self) -> Option<(usize, f32)> {
        let Some((_, _, Some(slot), Some(_), false, true, false)) = self.android_touch_held.creative_gesture else {
            return None;
        };
        if slot == 200 || self.android_touch_held.creative_gesture_half {
            return None;
        }
        let started = self.android_touch_held.creative_gesture_started?;
        let p = (started.elapsed().as_secs_f32() * 1000.0 / 450.0).clamp(0.0, 1.0);
        (p > 0.10).then_some((slot, p))
    }

    pub(in crate::game) fn android_creative_take_active_slides(
        &mut self,
    ) -> Vec<(horizon_client::items::ItemStack, usize, usize, f32)> {
        const SLIDE_MS: f32 = 150.0;
        let now = Instant::now();
        self.android_touch_held
            .creative_right_slides
            .retain(|(_, _, _, t)| now.duration_since(*t).as_secs_f32() * 1000.0 < SLIDE_MS);
        self.android_touch_held
            .creative_right_slides
            .iter()
            .map(|(st, from, to, t)| {
                let raw = (now.duration_since(*t).as_secs_f32() * 1000.0 / SLIDE_MS).clamp(0.0, 1.0);
                (st.clone(), *from, *to, 1.0 - (1.0 - raw).powi(3))
            })
            .collect()
    }

    /// Creates a standalone 3D player preview `Mob` when no world session exists yet
    /// so Title Screen and Skin Customization render a real 360°-rotatable Steve/skin model.
    fn android_ensure_preview_player_model(&mut self) {
        if self.player_model.is_none()
            && let Some(kind) = self.res.player_type().clone()
        {
            let mut m = horizon_client::mobs::Mob::new(
                0,
                kind,
                horizon_core::geometry::Vec3::ZERO,
                0.0,
            );
            m.body_yaw = 0.0;
            m.previous_body_yaw = 0.0;
            m.head_pitch = 0.0;
            m.slim = self.android_touch_held.skin_model_slim;
            self.player_model = Some(m);
        }
    }

    fn android_touch_shield_available(&self) -> bool {
        self.held()
            .into_iter()
            .chain(self.offhand.as_ref())
            .any(|s| self.blocks_attacks(s).is_some())
    }

    fn android_touch_item_held_use(&self) -> bool {
        self.held().is_some_and(|stack| {
            if horizon_client_render::touch::item_uses_on_tap(&stack.item) {
                return false;
            }
            let Some(info) = self.items().get(&stack.item) else {
                return false;
            };
            remote::item_has_use(info)
                || info.bundle
                || matches!(
                    &*stack.item,
                    "minecraft:firework_rocket" | "minecraft:lead" | "minecraft:name_tag"
                )
                || info.block.is_some_and(|state| {
                    let block = self.res.facts().get(state);
                    ["CropBlock", "StemBlock", "NetherWartBlock", "CocoaBlock"]
                        .iter()
                        .any(|class| block.has_class(class))
                })
                || self.blocks_attacks(stack).is_some()
        })
    }

    fn android_touch_entity_accepts_use(&mut self) -> bool {
        if [
            self.boat_hit().map(|h| h.1),
            self.cart_hit().map(|h| h.1),
            self.armor_stand_hit().map(|h| h.1),
            self.frame_hit().map(|h| h.1),
        ]
        .into_iter()
        .flatten()
        .any(|distance| self.before_block(distance))
        {
            return true;
        }
        self.mob_hit()
            .filter(|(_, distance, _)| self.before_block(*distance))
            .is_some_and(|(i, _, _)| {
                self.remote_mob_takes(i, horizon_client::first_person::Hand::Main)
                    || self.remote_mob_takes(i, horizon_client::first_person::Hand::Off)
            })
    }

    fn android_touch_context_use(&mut self) -> bool {
        if self.android_touch_entity_accepts_use() {
            return true;
        }
        let Some(hit) = self.pick() else {
            return false;
        };
        let state = self.world.block(hit.pos[0], hit.pos[1], hit.pos[2]);
        let b = self.res.behaviours();
        let data = b.data(state);
        let p = b.props;
        let table = &b.table;
        use horizon_world::level::classes::Class;
        data.chain.iter().any(|c| match c {
            Class::Door | Class::TrapDoor => {
                data.set_type.as_ref().is_some_and(|s| s.can_open_by_hand)
            }
            Class::Cake | Class::CandleCake => {
                self.creative
                    || self
                        .player
                        .as_ref()
                        .is_some_and(|p| p.health.food.food < 20)
            }
            Class::Composter => table.int(state, p.level) == 8,
            Class::CaveVines | Class::CaveVinesPlant => table.bool(state, p.berries),
            Class::SweetBerryBush => table.int(state, p.age) > 1,
            Class::Repeater | Class::Comparator | Class::DaylightDetector | Class::RedstoneWire => {
                self.mode != horizon_client::command::args::GameMode::Adventure
            }
            Class::FenceGate
            | Class::Button
            | Class::Lever
            | Class::Note
            | Class::Bell
            | Class::FlowerPot
            | Class::DragonEgg
            | Class::AbstractBed
            | Class::RespawnAnchor
            | Class::AbstractFurnace
            | Class::Anvil
            | Class::Barrel
            | Class::Beacon
            | Class::BrewingStand
            | Class::CartographyTable
            | Class::Chest
            | Class::Crafter
            | Class::CraftingTable
            | Class::Dispenser
            | Class::EnchantingTable
            | Class::EnderChest
            | Class::Grindstone
            | Class::Hopper
            | Class::Loom
            | Class::ShulkerBox
            | Class::Sign
            | Class::SmithingTable
            | Class::Stonecutter
            | Class::Lectern => true,
            _ => false,
        })
    }

    /// Keeps movement-state and item/context flags synchronized in `TouchControls`.
    pub(super) fn android_sync_touch_context(&mut self) {
        let in_menu = self.pad_in_menu();
        self.android_touch_controls.in_menu = in_menu;
        self.android_touch_controls.in_inventory =
            matches!(self.screen, Screen::Inventory | Screen::Creative);
        self.android_touch_controls.goy_rendered_by_ui = true;
        let flying = self.player.as_ref().is_some_and(|p| p.flying);
        let touching_water = self
            .player
            .as_ref()
            .is_some_and(|p| p.fluids.was_touching_water);
        self.android_touch_controls.vertical_movement = flying;
        self.android_touch_controls.swimming =
            self.player.as_ref().is_some_and(|p| p.swimming) || touching_water;
        self.android_touch_controls.mounted = self.riding.is_some();
        let is_vertical_or_mount = self.android_touch_controls.vertical_movement
            || self.android_touch_controls.swimming
            || self.android_touch_controls.mounted;
        if is_vertical_or_mount && !self.android_touch_held.was_vertical_or_mount {
            self.android_touch_controls.clear_sneak_toggle();
            self.android_touch_held.modal_sneak = false;
            self.toggles.0[0].set_down(false, false);
            self.android_set_toggle_key(KeyCode::ShiftLeft, false);
            self.android_touch_held.pad_keys.remove(&KeyCode::ShiftLeft);
            self.android_touch_held.pad_mask &= !(1 << 5);
        }
        self.android_touch_held.was_vertical_or_mount = is_vertical_or_mount;
        let sneak_key = self.player.as_ref().is_some_and(|p| p.shift_key_down);
        let local_crouch = self.player.as_ref().is_some_and(|p| p.local_crouching);
        // Starling-parity sneak indicator: lit while key held or actually crouching on ground.
        self.android_touch_controls.sneaking = sneak_key || (!flying && local_crouch);
        self.android_touch_controls.sprinting = self.player.as_ref().is_some_and(|p| p.sprinting);
        self.android_touch_controls.break_progress = self.android_current_mining_progress();

        // Item/shield/projectile/contextual-use sync (Starling 1:1 parity).
        self.android_touch_controls.shield_available = self.android_touch_shield_available();
        self.android_touch_controls.hold_uses_item = self.android_touch_item_held_use();
        self.android_touch_controls.projectile_crosshair = self
            .held()
            .is_some_and(|s| horizon_client_render::touch::projectile_crosshair(&s.item));
        if !in_menu
            && self.player.is_some()
            && self.android_touch_controls.settings.contextual_interact
            && (self.android_touch_held.touch_context_tick != self.ticks
                || self.android_touch_held.touch_context_slot != self.selected)
        {
            self.android_touch_held.touch_context_tick = self.ticks;
            self.android_touch_held.touch_context_slot = self.selected;
            self.android_touch_controls.context_use = self.android_touch_context_use();
        } else if in_menu || !self.android_touch_controls.settings.contextual_interact {
            self.android_touch_controls.context_use = false;
        }
    }

    /// Draws touch controls (MCPE / GoyControl), HUD Layout Editor, virtual mouse pointer,
    /// top-right Back button, Chat Helper Bar, and floating K / M / ... + Control Hub overlays.
    pub(super) fn android_draw_touch_overlay(&mut self, hud: &mut HudBatch) {
        self.android_sync_pointer();
        if self.android_touch_controls.editor.is_some() {
            let profile_name = &self.android_touch_controls.settings.preset_name;
            crate::touch_ui::draw_hud_editor(
                &self.android_touch_controls,
                hud,
                &self.gui.atlas,
                profile_name,
                None,
            );
            return;
        }
        self.android_touch_controls
            .viewport(hud.width.max(1.0) as u32, hud.height.max(1.0) as u32);
        self.android_sync_touch_context();
        let in_menu = self.android_touch_controls.in_menu;

        if self.android_touch_ui.virtual_mouse {
            let p = self.cursor.input();
            crate::touch_ui::draw_pointer(
                hud,
                &self.gui.atlas,
                (p.0, p.1),
                self.android_touch_controls
                    .settings
                    .virtual_mouse_pointer_scale,
            );
        }
        if self.player.is_some() && (in_menu || !self.ui.hide_gui) {
            self.android_touch_controls.draw(hud, &self.gui.atlas);
            crate::touch_ui::draw_goy_hud(
                &self.android_touch_controls,
                hud,
                &self.gui.atlas,
                in_menu,
                self.android_touch_ui.virtual_mouse,
            );
        }
        let on_title_main = self
            .title
            .as_ref()
            .is_some_and(|t| matches!(t.mode, horizon_client::title::Mode::Main));
        let on_skin_page = self.screen == Screen::Options
            && self.ui.options.page() == horizon_client_render::options_ui::Page::Skin;
        if !on_skin_page {
            self.android_touch_ui
                .draw(hud, &self.gui.atlas, in_menu);
        }
        let _ = on_title_main;

        // Authentic Minecraft stone-bevel Chat Helper Bar (↑ ↓ Tab ← → Clipboard) flush above input bar.
        if self.screen == Screen::Chat && self.title.is_none() {
            let rects = chat_helper_rects(hud.width, hud.height);
            let mut ui = crate::android_ui_theme::Ui::new(&self.gui.atlas, hud, (0.0, 0.0));
            let s = ui.batch.scale / ui.density;
            let white = 0xFFFF_FFFFu32;
            let shadow = 0xFF20_2020u32;
            for (r, label, key_opt) in rects {
                let [rx, ry, rw, rh] = [r[0] * s, r[1] * s, r[2] * s, r[3] * s];
                crate::touch_ui::draw_mcpe_bevel_button(&mut ui, [rx, ry, rw, rh], 0.94, false, Some(""));
                let cx = rx + rw * 0.5;
                let cy = ry + rh * 0.5;
                match key_opt {
                    Some(KeyCode::ArrowUp) => {
                        let px = (s * 1.15).max(1.2);
                        for (ox, oy, c) in [(0.8, 0.8, shadow), (0.0, 0.0, white)] {
                            ui.fill(cx - px * 0.5 + ox, cy - px * 3.0 + oy, px, px * 6.0, c);
                            ui.fill(cx - px * 1.5 + ox, cy - px * 2.0 + oy, px, px, c);
                            ui.fill(cx + px * 0.5 + ox, cy - px * 2.0 + oy, px, px, c);
                            ui.fill(cx - px * 2.5 + ox, cy - px * 1.0 + oy, px, px, c);
                            ui.fill(cx + px * 1.5 + ox, cy - px * 1.0 + oy, px, px, c);
                        }
                    }
                    Some(KeyCode::ArrowDown) => {
                        let px = (s * 1.15).max(1.2);
                        for (ox, oy, c) in [(0.8, 0.8, shadow), (0.0, 0.0, white)] {
                            ui.fill(cx - px * 0.5 + ox, cy - px * 3.0 + oy, px, px * 6.0, c);
                            ui.fill(cx - px * 1.5 + ox, cy + px * 1.0 + oy, px, px, c);
                            ui.fill(cx + px * 0.5 + ox, cy + px * 1.0 + oy, px, px, c);
                            ui.fill(cx - px * 2.5 + ox, cy + oy, px, px, c);
                            ui.fill(cx + px * 1.5 + ox, cy + oy, px, px, c);
                        }
                    }
                    Some(KeyCode::ArrowLeft) => {
                        let px = (s * 1.15).max(1.2);
                        for (ox, oy, c) in [(0.8, 0.8, shadow), (0.0, 0.0, white)] {
                            ui.fill(cx - px * 3.0 + ox, cy - px * 0.5 + oy, px * 6.0, px, c);
                            ui.fill(cx - px * 2.0 + ox, cy - px * 1.5 + oy, px, px, c);
                            ui.fill(cx - px * 2.0 + ox, cy + px * 0.5 + oy, px, px, c);
                            ui.fill(cx - px * 1.0 + ox, cy - px * 2.5 + oy, px, px, c);
                            ui.fill(cx - px * 1.0 + ox, cy + px * 1.5 + oy, px, px, c);
                        }
                    }
                    Some(KeyCode::ArrowRight) => {
                        let px = (s * 1.15).max(1.2);
                        for (ox, oy, c) in [(0.8, 0.8, shadow), (0.0, 0.0, white)] {
                            ui.fill(cx - px * 3.0 + ox, cy - px * 0.5 + oy, px * 6.0, px, c);
                            ui.fill(cx + px * 1.0 + ox, cy - px * 1.5 + oy, px, px, c);
                            ui.fill(cx + px * 1.0 + ox, cy + px * 0.5 + oy, px, px, c);
                            ui.fill(cx + oy * 0.0 + ox, cy - px * 2.5 + oy, px, px, c);
                            ui.fill(cx + ox, cy + px * 1.5 + oy, px, px, c);
                        }
                    }
                    None => {
                        // Crisp pixel Clipboard / Paste icon.
                        let px = (s * 1.05).max(1.1);
                        for (ox, oy, c) in [(0.8, 0.8, shadow), (0.0, 0.0, white)] {
                            ui.fill(cx - px * 3.0 + ox, cy - px * 3.0 + oy, px * 6.0, px, c);
                            ui.fill(cx - px * 3.0 + ox, cy + px * 3.0 + oy, px * 6.0, px, c);
                            ui.fill(cx - px * 3.0 + ox, cy - px * 3.0 + oy, px, px * 7.0, c);
                            ui.fill(cx + px * 2.0 + ox, cy - px * 3.0 + oy, px, px * 7.0, c);
                            ui.fill(cx - px * 1.5 + ox, cy - px * 4.0 + oy, px * 3.0, px * 1.8, c);
                            ui.fill(cx - px * 1.5 + ox, cy - px * 0.5 + oy, px * 3.0, px * 0.9, c);
                            ui.fill(cx - px * 1.5 + ox, cy + px * 1.2 + oy, px * 2.2, px * 0.9, c);
                        }
                    }
                    _ => {
                        ui.centered_fit(
                            crate::android_ui_theme::Face::SemiBold,
                            9.6,
                            [rx + 0.8, ry + 0.8, rw, rh],
                            shadow,
                            label,
                        );
                        ui.centered_fit(
                            crate::android_ui_theme::Face::SemiBold,
                            9.6,
                            [rx, ry, rw, rh],
                            white,
                            label,
                        );
                    }
                }
            }
        }

        // Built-in Android SmartF3 compact HUD overlay (top-left).
        // Built-in FPS Counter overlay (works both standalone and when fps_overlay.hmod is enabled).
        if !in_menu
            && !self.ui.hide_gui
            && !self.debug
            && self.android_touch_controls.settings.mods_master_enabled
            && !self.android_touch_controls.settings.mod_smart_f3_enabled
            && self.android_touch_controls.settings.mod_fps_overlay_enabled
            && self.player.is_some()
        {
            use horizon_client::hud::rgba;
            let now = Instant::now();
            if self.android_touch_held.cached_hud_at.is_none_or(|t| now.duration_since(t) >= Duration::from_millis(250)) {
                self.android_touch_held.cached_fps_text = format!("{:.0} FPS", self.fps);
                self.android_touch_held.cached_hud_at = Some(now);
            }
            let fps_txt = &self.android_touch_held.cached_fps_text;
            let tw = HudBatch::text_width(&self.gui.atlas, fps_txt);
            hud.fill(&self.gui.atlas, 4.0, 26.0, tw + 8.0, 14.0, rgba(16, 16, 16, 0xB8));
            hud.text(&self.gui.atlas, fps_txt, 8.0, 29.0, rgba(0x7B, 0xE8, 0x8A, 255), true);
        }

        // Built-in Android SmartF3 compact HUD overlay (fallback until official MIT SmartF3 renders).
        if !in_menu
            && !self.ui.hide_gui
            && !self.debug
            && self.android_touch_controls.settings.mods_master_enabled
            && self.android_touch_controls.settings.mod_smart_f3_enabled
            && let Some(p) = self.player.as_ref()
        {
            use horizon_client::hud::rgba;
            let now = Instant::now();
            if self.android_touch_held.cached_f3_l1.is_empty()
                || self.android_touch_held.cached_hud_at.is_none_or(|t| now.duration_since(t) >= Duration::from_millis(250))
            {
                let facing = match (((self.yaw.rem_euclid(360.0)) + 45.0) / 90.0) as i32 % 4 {
                    0 => "S (+Z)",
                    1 => "W (-X)",
                    2 => "N (-Z)",
                    _ => "E (+X)",
                };
                let day = self.world.day_time.div_euclid(24000);
                let tod = self.world.day_time.rem_euclid(24000);
                let hour = ((tod / 1000) + 6) % 24;
                let min = ((tod % 1000) * 60) / 1000;
                self.android_touch_held.cached_f3_l1 = format!("FPS: {:.0}  {}", self.fps, facing);
                self.android_touch_held.cached_f3_l2 = format!(
                    "XYZ: {:.0} / {:.0} / {:.0}",
                    p.position.x, p.position.y, p.position.z
                );
                self.android_touch_held.cached_f3_l3 = format!("Day {day}  {hour:02}:{min:02}");
                let pose_tag = match p.pose {
                    crate::pose::Pose::Crouching => "cr",
                    crate::pose::Pose::Swimming => "sw",
                    crate::pose::Pose::FallFlying => "el",
                    crate::pose::Pose::Sleeping => "sl",
                    _ => "st",
                };
                let model_cr = u8::from(self.player_model.as_ref().is_some_and(|m| m.extra.crouching));
                self.android_touch_held.cached_f3_l4 = format!(
                    "sh:{} lc:{} p:{} mc:{} f:{} sp:{}",
                    u8::from(p.shift_key_down),
                    u8::from(p.local_crouching),
                    pose_tag,
                    model_cr,
                    u8::from(p.flying),
                    u8::from(p.sprinting)
                );
                self.android_touch_held.cached_hud_at = Some(now);
            }
            let x = 4.0;
            let y = 26.0;
            let w = 138.0;
            let h = 55.0;
            hud.fill(&self.gui.atlas, x, y, w, h, rgba(16, 16, 16, 0xB8));
            hud.fill(&self.gui.atlas, x, y, w, 1.0, rgba(110, 110, 110, 255));
            hud.fill(&self.gui.atlas, x, y + h - 1.0, w, 1.0, rgba(40, 40, 40, 255));
            hud.fill(&self.gui.atlas, x, y, 1.0, h, rgba(110, 110, 110, 255));
            hud.fill(&self.gui.atlas, x + w - 1.0, y, 1.0, h, rgba(40, 40, 40, 255));
            hud.text(&self.gui.atlas, &self.android_touch_held.cached_f3_l1, x + 4.0, y + 5.0, rgba(0x7B, 0xE8, 0x8A, 255), true);
            hud.text(&self.gui.atlas, &self.android_touch_held.cached_f3_l2, x + 4.0, y + 17.0, rgba(255, 255, 255, 255), true);
            hud.text(&self.gui.atlas, &self.android_touch_held.cached_f3_l3, x + 4.0, y + 29.0, rgba(0xD8, 0xD8, 0xD8, 255), true);
            hud.text(&self.gui.atlas, &self.android_touch_held.cached_f3_l4, x + 4.0, y + 41.0, rgba(0xFF, 0xE0, 0x66, 255), true);
        }

        // Built-in Android Zoom toggle chip (top-right, clear of Jump/Ascend/Sneak buttons).
        if !in_menu
            && !self.ui.hide_gui
            && self.android_touch_controls.settings.mods_master_enabled
            && self.android_touch_controls.settings.mod_zoom_enabled
            && self.player.is_some()
        {
            use horizon_client::hud::rgba;
            let zy = if self.android_touch_controls.settings.mod_minimap_enabled {
                26.0
                    + self
                        .android_touch_controls
                        .settings
                        .mod_minimap_size
                        .clamp(48.0, 120.0)
                    + 6.0
            } else {
                26.0
            };
            let [zx, zw, zh] = [hud.width - 48.0, 42.0, 18.0];
            let on = self.android_touch_ui.zoom_active;
            hud.fill(
                &self.gui.atlas,
                zx,
                zy,
                zw,
                zh,
                if on {
                    rgba(0x2E, 0x7D, 0x32, 0xE0)
                } else {
                    rgba(0x20, 0x20, 0x20, 0xB8)
                },
            );
            hud.fill(
                &self.gui.atlas,
                zx,
                zy,
                zw,
                1.0,
                if on {
                    rgba(0x7B, 0xE8, 0x8A, 255)
                } else {
                    rgba(0x8B, 0x8B, 0x8B, 255)
                },
            );
            hud.fill(&self.gui.atlas, zx, zy + zh - 1.0, zw, 1.0, rgba(0x1A, 0x1A, 0x1A, 255));
            let lbl = "Zoom";
            let tw = HudBatch::text_width(&self.gui.atlas, lbl);
            hud.text(
                &self.gui.atlas,
                lbl,
                zx + ((zw - tw) * 0.5).max(2.0),
                zy + 5.0,
                rgba(255, 255, 255, 255),
                true,
            );
        }

        // Title Screen 3D Player standing directly on panorama + vanilla Customize... button (Starling geometry, no "Playing as...").
        if self.screen == Screen::Playing
            && self
                .title
                .as_ref()
                .is_some_and(|t| matches!(t.mode, horizon_client::title::Mode::Main))
            && hud.width >= 360.0
        {
            use horizon_client::hud::rgba;
            self.ensure_skin_prefs_loaded();
            if !self.android_touch_held.title_yaw_initialized {
                self.android_touch_held.title_yaw_initialized = true;
                self.android_touch_held.title_yaw = 25.0;
            }
            self.android_ensure_preview_player_model();
            let (px0, py0, px1, py1, size, bx, by, bw, bh) = Self::title_card_geo(hud.width, hud.height);
            let mid = (px0 + px1) * 0.5;
            if self.player_model.is_some() {
                self.draw_player_preview_yaw(
                    hud,
                    px0,
                    py0,
                    px1,
                    py1,
                    size,
                    0.0625,
                    self.android_touch_held.title_yaw,
                );
            } else {
                // Proper ABGR Steve avatar preview when no world session model is loaded yet.
                let ay = py0 + 8.0;
                let head = 22.0;
                let body_h = 26.0;
                let leg_h = 24.0;
                hud.fill(&self.gui.atlas, mid - head * 0.5, ay, head, head, rgba(0xC6, 0x9C, 0x72, 255));
                hud.fill(&self.gui.atlas, mid - head * 0.5, ay, head, 6.0, rgba(0x4A, 0x2F, 0x1B, 255));
                hud.fill(&self.gui.atlas, mid - 7.0, ay + 10.0, 3.5, 2.5, rgba(0x2A, 0x2A, 0x5A, 255));
                hud.fill(&self.gui.atlas, mid + 3.5, ay + 10.0, 3.5, 2.5, rgba(0x2A, 0x2A, 0x5A, 255));
                hud.fill(&self.gui.atlas, mid - 4.0, ay + 15.0, 8.0, 2.5, rgba(0x8A, 0x5A, 0x3C, 255));
                hud.fill(&self.gui.atlas, mid - head * 0.5, ay + head, head, body_h, rgba(0x00, 0xA8, 0xA8, 255));
                hud.fill(&self.gui.atlas, mid - head * 0.5 - 8.0, ay + head, 8.0, 22.0, rgba(0x00, 0xA8, 0xA8, 255));
                hud.fill(&self.gui.atlas, mid - head * 0.5 - 8.0, ay + head + 16.0, 8.0, 8.0, rgba(0xC6, 0x9C, 0x72, 255));
                hud.fill(&self.gui.atlas, mid + head * 0.5, ay + head, 8.0, 22.0, rgba(0x00, 0xA8, 0xA8, 255));
                hud.fill(&self.gui.atlas, mid + head * 0.5, ay + head + 16.0, 8.0, 8.0, rgba(0xC6, 0x9C, 0x72, 255));
                hud.fill(&self.gui.atlas, mid - head * 0.5, ay + head + body_h, head * 0.48, leg_h, rgba(0x3E, 0x4A, 0x9E, 255));
                hud.fill(&self.gui.atlas, mid + 0.5, ay + head + body_h, head * 0.48, leg_h, rgba(0x3E, 0x4A, 0x9E, 255));
            }
            let uname = self.options.player_name();
            let short_u: String = uname.chars().take(16).collect();
            let utw = HudBatch::text_width(&self.gui.atlas, &short_u);
            hud.text(
                &self.gui.atlas,
                &short_u,
                (mid - utw * 0.5).max(px0),
                (py0 - 12.0).max(4.0),
                rgba(255, 255, 255, 255),
                true,
            );
            // Draw clean vanilla-styled bordered button at exact Starling 90px width.
            hud.fill(&self.gui.atlas, bx, by, bw, bh, rgba(0x00, 0x00, 0x00, 255));
            hud.fill(&self.gui.atlas, bx + 1.0, by + 1.0, bw - 2.0, bh - 2.0, rgba(0x6F, 0x6F, 0x6F, 255));
            hud.fill(&self.gui.atlas, bx + 1.0, by + 1.0, bw - 2.0, 1.0, rgba(0xAA, 0xAA, 0xAA, 255));
            hud.fill(&self.gui.atlas, bx + 1.0, by + 1.0, 1.0, bh - 2.0, rgba(0xAA, 0xAA, 0xAA, 255));
            hud.fill(&self.gui.atlas, bx + 1.0, by + bh - 2.0, bw - 2.0, 1.0, rgba(0x55, 0x55, 0x55, 255));
            hud.fill(&self.gui.atlas, bx + bw - 2.0, by + 1.0, 1.0, bh - 2.0, rgba(0x55, 0x55, 0x55, 255));
            let clbl = "Customize...";
            let ctw = HudBatch::text_width(&self.gui.atlas, clbl);
            hud.text(
                &self.gui.atlas,
                clbl,
                bx + ((bw - ctw) * 0.5).max(2.0),
                by + 6.0,
                rgba(255, 255, 255, 255),
                true,
            );
        }

        if self.slot_touch_active() {
            self.android_draw_slot_touch_overlay(hud);
        }

        if self.screen == Screen::Options
            && self.ui.options.page() == horizon_client_render::options_ui::Page::Skin
        {
            self.draw_starling_skin_screen(hud);
        } else {
            self.android_touch_ui.draw_floating_menu(
                hud,
                &self.gui.atlas,
                &self.android_touch_controls.settings,
            );
        }
    }

    /// Routes touch events on Android to:
    /// 1. HUD Layout Editor (when open)
    /// 2. Floating K / M / ... buttons, Control Hub, K/M modals (respecting Pin pass-through) & Launcher dialog
    /// 3. Chat Helper Bar (↑ ↓ Tab ← → Clipboard)
    /// 4. Top-right Back button (in menus)
    /// 5. In-inventory touch overlay buttons (`...` closes inventory, `↓` toggles shift)
    /// 6. Universal touch scroll & menu mouse forwarding OR full multi-touch in-game controls
    pub(super) fn android_handle_touch(
        &mut self,
        event_loop: &dyn event_loop::EventLoopCtl,
        touch: Touch,
    ) -> bool {
        let mut scratch = self.android_gui_batch();
        let (gw, gh) = (scratch.width.max(1.0), scratch.height.max(1.0));
        let p_gui = [
            touch.location.x as f32 / scratch.scale.max(0.01),
            touch.location.y as f32 / scratch.scale.max(0.01),
        ];
        let p_norm = [(p_gui[0] / gw).clamp(0.0, 1.0), (p_gui[1] / gh).clamp(0.0, 1.0)];

        // 1. HUD Layout Editor
        if self.android_touch_controls.editor.is_some() {
            let started = touch.phase == TouchPhase::Started;
            let ended = matches!(touch.phase, TouchPhase::Ended | TouchPhase::Cancelled);
            let save = crate::touch_ui::touch_hud_editor(
                &mut self.android_touch_controls,
                &mut scratch,
                &self.gui.atlas,
                touch.id,
                p_norm,
                started,
                ended,
            );
            if save {
                let _ = self.android_touch_controls.settings.save();
            }
            return true;
        }

        // 2. Floating K/M/... buttons, Control Hub, K/M modals & Launcher confirm dialog
        if let Some(action) = self.android_touch_ui.floating_menu_touch(
            &mut scratch,
            &self.gui.atlas,
            touch.id,
            touch.phase,
            p_gui,
            &mut self.android_touch_controls.settings,
        ) {
            if self.android_touch_held.ui_touch.take().is_some()
                && !matches!(self.screen, Screen::Inventory | Screen::Creative)
            {
                self.handle_window_event_inner(
                    event_loop,
                    WindowEvent::MouseInput {
                        device_id: DeviceId::dummy(),
                        state: ElementState::Released,
                        button: MouseButton::Left,
                    },
                );
            }
            self.android_touch_held.ui_scroll = None;
            self.android_apply_menu_action(event_loop, action);
            return true;
        }
        let picker_blocking = self.android_touch_ui.custom_input_picker
            != horizon_client_render::android_touch::PickerStep::None
            && !self.android_touch_ui.modal_pin;
        if self.android_touch_ui.floating_menu
            || self.android_touch_ui.confirm_launcher_open
            || self.android_touch_ui.presets_modal_open
            || picker_blocking
        {
            if self.android_touch_held.ui_touch.take().is_some()
                && !matches!(self.screen, Screen::Inventory | Screen::Creative)
            {
                self.handle_window_event_inner(
                    event_loop,
                    WindowEvent::MouseInput {
                        device_id: DeviceId::dummy(),
                        state: ElementState::Released,
                        button: MouseButton::Left,
                    },
                );
            }
            return true;
        }

        // 3. Chat Helper Bar (↑ ↓ Tab ← → Clipboard) — swallow all phases so no phantom MouseInput::Released leaks into Chat.
        if self.screen == Screen::Chat && self.title.is_none() {
            for (r, _, key_opt) in chat_helper_rects(gw, gh) {
                if p_gui[0] >= r[0]
                    && p_gui[0] <= r[0] + r[2]
                    && p_gui[1] >= r[1]
                    && p_gui[1] <= r[1] + r[3]
                {
                    if touch.phase == TouchPhase::Started {
                        if let Some(key) = key_opt {
                            self.chat_key_code(key, None);
                        } else {
                            let text = horizon_client_render::android_runtime::clipboard_get()
                                .unwrap_or_else(|| {
                                    use horizon_client::clipboard::Clipboard;
                                    self.clipboard.get()
                                });
                            if !text.is_empty() {
                                self.chat_type(&text);
                            }
                        }
                    }
                    return true;
                }
            }
        }

        let in_menu = self.pad_in_menu();

        // Title Screen Player Card "Customize..." button + 360-degree drag rotation on character box (Starling geometry).
        if self.screen == Screen::Playing
            && self
                .title
                .as_ref()
                .is_some_and(|t| matches!(t.mode, horizon_client::title::Mode::Main))
            && gw >= 360.0
        {
            let (px0, py0, px1, py1, _size, bx, by, bw, bh) = Self::title_card_geo(gw, gh);
            let on_preview = p_gui[0] >= px0 && p_gui[0] <= px1 && p_gui[1] >= py0 && p_gui[1] <= py1;
            if touch.phase == TouchPhase::Started {
                if p_gui[0] >= bx && p_gui[0] <= bx + bw && p_gui[1] >= by && p_gui[1] <= by + bh {
                    self.audio.play_button_click();
                    self.open_options_at(true, horizon_client_render::options_ui::Page::Skin);
                    return true;
                }
                if on_preview {
                    self.android_touch_held.title_yaw_drag = Some((touch.id, p_gui[0]));
                    return true;
                }
            } else if touch.phase == TouchPhase::Moved
                && let Some((id, last_x)) = self.android_touch_held.title_yaw_drag
                && id == touch.id
            {
                let dx = p_gui[0] - last_x;
                self.android_touch_held.title_yaw =
                    (self.android_touch_held.title_yaw - dx * 2.0).rem_euclid(360.0);
                self.android_touch_held.title_yaw_drag = Some((id, p_gui[0]));
                return true;
            } else if matches!(touch.phase, TouchPhase::Ended | TouchPhase::Cancelled)
                && self.android_touch_held.title_yaw_drag.is_some_and(|(id, _)| id == touch.id)
            {
                self.android_touch_held.title_yaw_drag = None;
                return true;
            }
        }

        // In-world Zoom utility chip toggle (top-right, clear of Jump/Ascend/Sneak).
        if !in_menu
            && !self.ui.hide_gui
            && self.android_touch_controls.settings.mods_master_enabled
            && self.android_touch_controls.settings.mod_zoom_enabled
            && self.player.is_some()
            && touch.phase == TouchPhase::Started
        {
            let zy = if self.android_touch_controls.settings.mod_minimap_enabled {
                26.0
                    + self
                        .android_touch_controls
                        .settings
                        .mod_minimap_size
                        .clamp(48.0, 120.0)
                    + 6.0
            } else {
                26.0
            };
            let [zx, zw, zh] = [gw - 48.0, 42.0, 18.0];
            if p_gui[0] >= zx && p_gui[0] <= zx + zw && p_gui[1] >= zy && p_gui[1] <= zy + zh {
                self.android_touch_controls.ignore(touch.id);
                self.android_touch_ui.zoom_active = !self.android_touch_ui.zoom_active;
                self.audio.play_button_click();
                return true;
            }
        }

        // 4. Top-right Back button in menus (hidden on main Title screen)
        let on_title_main = self
            .title
            .as_ref()
            .is_some_and(|t| matches!(t.mode, horizon_client::title::Mode::Main));
        if in_menu && !on_title_main && touch.phase == TouchPhase::Started {
            if matches!(
                self.android_touch_ui.action(gw, gh, p_gui, true),
                Some(crate::touch_ui::Action::Key(KeyCode::Escape))
            ) {
                let _ = self.pad_back();
                return true;
            }
        }

        // 4b. Exact Starling 2-column Skin Customization screen (`Page::Skin`).
        if self.screen == Screen::Options
            && self.ui.options.page() == horizon_client_render::options_ui::Page::Skin
        {
            return self.touch_starling_skin_screen(touch, gw, gh, p_gui);
        }

        // 5. In-inventory MCPE overlay buttons (`...` closes inventory, `↓` toggles shift-click)
        // plus optional Inventory Walk Controls (`Move`/`Jump`/`Sprint`) when enabled.
        if matches!(self.screen, Screen::Inventory | Screen::Creative) && self.player.is_some() {
            use horizon_client_render::android_touch::Control;
            self.android_touch_controls
                .viewport(gw.max(1.0) as u32, gh.max(1.0) as u32);
            self.android_touch_controls.in_menu = true;
            self.android_touch_controls.in_inventory = true;
            let hit_ctrl = self.android_touch_controls.control_at(p_norm);
            if self.android_touch_controls.settings.control_style
                == horizon_client_render::android_touch::ControlStyle::Mcpe
            {
                if hit_ctrl == Some(Control::Inventory) {
                    if touch.phase == TouchPhase::Started {
                        self.audio.play_button_click();
                        let _ = self.pad_back();
                    }
                    return true;
                }
                if hit_ctrl == Some(Control::Sneak) {
                    if touch.phase == TouchPhase::Started {
                        let next = !self.android_touch_controls.inventory_shift;
                        self.android_touch_controls.inventory_shift = next;
                        // Do NOT hold global ShiftLeft here — SlotTouch & Split Creative read `inventory_shift` directly (B5).
                    }
                    return true;
                }
            }
            let started = touch.phase == TouchPhase::Started;
            let ended = matches!(touch.phase, TouchPhase::Ended | TouchPhase::Cancelled);
            let owned_inv_walk = self.android_touch_held.inv_walk_fingers.contains(&touch.id);
            let start_inv_walk = started
                && self.android_touch_controls.settings.inventory_controls
                && matches!(
                    hit_ctrl,
                    Some(Control::Move | Control::Jump | Control::Sprint)
                );
            if start_inv_walk || owned_inv_walk {
                if start_inv_walk {
                    self.android_touch_held.inv_walk_fingers.insert(touch.id);
                }
                if ended {
                    self.android_touch_held.inv_walk_fingers.remove(&touch.id);
                }
                let _ = self
                    .android_touch_controls
                    .update(touch.id, p_norm, started, ended);
                self.android_sync_pad_state();
                return true;
            }
        }

        // 6. In-world multi-touch controls (MCPE / GoyControl)
        if !in_menu && self.player.is_some() {
            if touch.phase == TouchPhase::Started {
                self.android_sync_touch_context();
            }
            if touch.phase == TouchPhase::Cancelled {
                let _ = self
                    .android_touch_controls
                    .update(touch.id, p_norm, false, true);
                self.android_sync_pad_state();
                return true;
            }
            let started = touch.phase == TouchPhase::Started;
            let ended = touch.phase == TouchPhase::Ended;
            self.android_touch_controls
                .viewport(gw.max(1.0) as u32, gh.max(1.0) as u32);
            self.android_touch_controls.in_menu = false;
            self.android_touch_controls.in_inventory = false;
            if started
                && !self.ui.hide_gui
                && self.android_touch_controls.control_at(p_norm).is_none()
                && self.android_touch_controls.custom_at(p_norm).is_none()
            {
                if let Some(slot) =
                    horizon_client_render::android_touch::hotbar_slot(gw, gh, p_gui)
                {
                    self.android_touch_controls.ignore(touch.id);
                    self.selected = slot;
                    self.audio.play_button_click();
                    return true;
                }
            }
            let look_delta = self
                .android_touch_controls
                .update(touch.id, p_norm, started, ended);
            if look_delta[0].abs() > 0.0001 || look_delta[1].abs() > 0.0001 {
                let s = &self.android_touch_controls.settings;
                let sens = s.sensitivity.clamp(0.1, 4.0) as f64;
                let sens_h = s.sensitivity_horizontal.clamp(0.25, 3.0) as f64;
                let sens_v = s.sensitivity_vertical.clamp(0.25, 3.0) as f64;
                // Match Starling touch/aim.rs `camera_delta`: normalize by max(gw, gh) so 100px X == 100px Y
                // and a drag across the long side turns 180°, scaled by mouse sensitivity & zoom_turn_scale().
                let scale = gw.max(gh).max(1.0) as f64;
                let mouse_scale = f64::from((self.settings.sensitivity * 2.0).clamp(0.1, 4.0));
                let zoom_scale = self.zoom_turn_scale();
                let sign_x = if self.settings.invert_x { -1.0 } else { 1.0 };
                let sign_y = if s.invert_y || self.settings.invert_y {
                    -1.0
                } else {
                    1.0
                };
                const TURN_DEG_PER_UNIT: f64 = 0.15;
                let dx = (look_delta[0] as f64 * (gw as f64 / scale) * 180.0 * sens * sens_h * mouse_scale * zoom_scale * sign_x)
                    / TURN_DEG_PER_UNIT;
                let dy = (look_delta[1] as f64 * (gh as f64 / scale) * 180.0 * sens * sens_v * mouse_scale * zoom_scale * sign_y)
                    / TURN_DEG_PER_UNIT;
                self.look_turn(dx, dy);
            }
            self.android_sync_pad_state();
            return true;
        }

        // 6.5 Starling Split Creative touch gestures (clean-room state machine):
        // - Tap 1x catalog/right => select ONLY (NO floating carried item).
        // - Tap 2x catalog / slow tap >= 350ms right => unselect.
        // - Tap right slot while catalog selected => place stack AND immediately clear catalog selection (no double-dup).
        // - Double-tap < 350ms right => vanilla Shift+Click quick-move (merge partial stacks first, then leftmost empty) + slide.
        // - Tap slot B while A selected => swap (diff item) or merge up to item_max_stack (same item, remainder stays) + slide.
        // - Long-press >= 450ms right => select half stack live (+ gentle haptic, top green half bar).
        // - Drag unselected stack right (> 5 GUI px) => lift & float immediately.
        // - Drag selected/held stack right (> 5 GUI px) => split across compatible slots (origin & result excluded).
        // - Cancelled => rollback cleanly with zero item loss.
        if self.screen == Screen::Creative
            && self.creative_split_fit(scratch.width)
            && !self.creative_inventory_open()
        {
            let (rx, ry) = Self::creative_split_origin(&scratch, true);
            let near_right_trash = |pt: [f32; 2]| -> bool {
                let tx = rx + Creative::TRASH_POSITION.0 + 8.0;
                let ty = ry + Creative::TRASH_POSITION.1 + 8.0;
                (pt[0] - tx).abs() <= 11.0 && (pt[1] - ty).abs() <= 11.0
            };
            let on_right_player = |pt: [f32; 2]| -> bool {
                pt[0] >= rx + 73.0 && pt[0] <= rx + 105.0 && pt[1] >= ry + 6.0 && pt[1] <= ry + 49.0
            };
            // 3D player preview spin inside Split Creative right panel.
            if touch.phase == TouchPhase::Started
                && on_right_player(p_gui)
                && self.android_touch_held.creative_gesture.is_none()
                && self.carried.is_none()
            {
                self.android_touch_held.slot_touch_turn = Some((touch.id, p_gui[0]));
                return true;
            }
            if touch.phase == TouchPhase::Moved
                && let Some((tid, last_x)) = self.android_touch_held.slot_touch_turn
                && tid == touch.id
            {
                let dx = p_gui[0] - last_x;
                self.android_touch_held.slot_touch_spin =
                    (self.android_touch_held.slot_touch_spin - dx * 2.5).rem_euclid(360.0);
                self.android_touch_held.slot_touch_turn = Some((tid, p_gui[0]));
                return true;
            }
            if matches!(touch.phase, TouchPhase::Ended | TouchPhase::Cancelled)
                && self
                    .android_touch_held
                    .slot_touch_turn
                    .is_some_and(|(tid, _)| tid == touch.id)
            {
                self.android_touch_held.slot_touch_turn = None;
                return true;
            }

            fn get_right_slot_mut<'a, 'g>(
                this: &'a mut Game<'g>,
                slot: usize,
            ) -> Option<&'a mut Option<horizon_client::items::ItemStack>> {
                match slot {
                    0..36 => Some(&mut this.inventory[slot]),
                    100..104 => Some(&mut this.craft_grid[slot - 100]),
                    560..564 => Some(&mut this.armor[slot - 560]),
                    564 => Some(&mut this.offhand),
                    _ => None,
                }
            }

            match touch.phase {
                TouchPhase::Started => {
                    if let Some((item_idx, st)) = self.android_creative_catalog_at(&scratch, p_gui) {
                        self.android_touch_held.creative_gesture =
                            Some((touch.id, p_gui, Some(item_idx), Some(st), false, false, false));
                        self.android_touch_held.creative_gesture_started = Some(Instant::now());
                        self.android_touch_held.creative_gesture_half = false;
                        return true;
                    }
                    // Fix 2: tapping empty catalog grid area while a player item is selected deletes that item (Starling parity).
                    if self.android_creative_on_catalog_grid(&scratch, p_gui)
                        && let Some(prev) = self.android_touch_held.creative_selected_right.take()
                    {
                        self.android_touch_held.creative_selected_right_half = false;
                        if prev != 200 {
                            let before = (prev >= 560).then(|| self.player_equipment());
                            if let Some(s) = get_right_slot_mut(self, prev) {
                                *s = None;
                            }
                            if let Some(before) = before {
                                self.player_equipment_changed(&before);
                                self.apply_equipment();
                            }
                            if self.remote.is_some() {
                                self.send_creative_slots();
                            }
                        }
                        self.audio.play_button_click();
                        return true;
                    }
                    if self.android_creative_on_right_panel(&scratch, p_gui) {
                        if near_right_trash(p_gui) {
                            if self.android_touch_controls.inventory_shift {
                                let before = self.player_equipment();
                                self.carried = None;
                                for s in &mut self.inventory {
                                    *s = None;
                                }
                                for s in &mut self.craft_grid {
                                    *s = None;
                                }
                                for s in &mut self.armor {
                                    *s = None;
                                }
                                self.offhand = None;
                                self.player_equipment_changed(&before);
                                self.apply_equipment();
                                Self::android_creative_clear_selection();
                                self.android_touch_held.creative_selected_right = None;
                                self.android_touch_held.creative_selected_right_half = false;
                                if self.remote.is_some() {
                                    self.send_creative_slots();
                                }
                                self.audio.play_button_click();
                                return true;
                            }
                            if self.carried.is_some() {
                                self.carried = None;
                                self.audio.play_button_click();
                                return true;
                            }
                            if Self::android_creative_selected_item().is_some() {
                                Self::android_creative_clear_selection();
                                self.audio.play_button_click();
                                return true;
                            }
                            if let Some(prev) = self.android_touch_held.creative_selected_right.take() {
                                self.android_touch_held.creative_selected_right_half = false;
                                if prev != 200 {
                                    let before = (prev >= 560).then(|| self.player_equipment());
                                    if let Some(s) = get_right_slot_mut(self, prev) {
                                        *s = None;
                                    }
                                    if let Some(before) = before {
                                        self.player_equipment_changed(&before);
                                        self.apply_equipment();
                                    }
                                    if self.remote.is_some() {
                                        self.send_creative_slots();
                                    }
                                }
                                self.audio.play_button_click();
                                return true;
                            }
                        }
                        if let Some(rslot) = self.android_creative_right_slot_at(&scratch, p_gui) {
                            // Placing a selected catalog item clears the catalog selection immediately (prevents double-duplication).
                            if self.carried.is_none()
                                && Self::android_creative_selected_item().is_some()
                                && rslot != 200
                            {
                                if self.android_creative_place_selected_into(rslot) {
                                    Self::android_creative_clear_selection();
                                    self.audio.play_button_click();
                                }
                                self.android_touch_held.creative_selected_right = None;
                                self.android_touch_held.creative_selected_right_half = false;
                                return true;
                            }
                            let existing = self.android_creative_right_stack(rslot);
                            if self.carried.is_some()
                                || existing.is_some()
                                || self.android_touch_held.creative_selected_right.is_some()
                            {
                                self.android_touch_held.creative_gesture = Some((
                                    touch.id,
                                    p_gui,
                                    Some(rslot),
                                    existing,
                                    self.carried.is_some(),
                                    true,
                                    false,
                                ));
                                self.android_touch_held.creative_gesture_started = Some(Instant::now());
                                self.android_touch_held.creative_gesture_half = false;
                                return true;
                            }
                        }
                    } else if !self.android_creative_on_left_panel(&scratch, p_gui) {
                        // Fix 1: tapping outside both Split Creative panels throws the selected player item into the world.
                        if self.carried.is_some() {
                            self.click_open_inventory(None, 0, horizon_client::menu::Input::Pickup);
                            if self.remote.is_some() {
                                self.send_creative_slots();
                            }
                            self.audio.play_button_click();
                            return true;
                        }
                        if let Some(prev) = self.android_touch_held.creative_selected_right.take() {
                            let half = std::mem::take(&mut self.android_touch_held.creative_selected_right_half);
                            if prev != 200 {
                                let before = (prev >= 560).then(|| self.player_equipment());
                                let thrown = if let Some(s) = get_right_slot_mut(self, prev) {
                                    if half && let Some(st) = s.as_mut() && st.count > 1 {
                                        let take = st.count.div_ceil(2);
                                        let mut out = st.clone();
                                        out.count = take;
                                        st.count -= take;
                                        Some(out)
                                    } else {
                                        s.take()
                                    }
                                } else {
                                    None
                                };
                                if let Some(before) = before {
                                    self.player_equipment_changed(&before);
                                    self.apply_equipment();
                                }
                                if let Some(st) = thrown {
                                    self.carried = Some(st);
                                    self.click_open_inventory(None, 0, horizon_client::menu::Input::Pickup);
                                    if self.remote.is_some() {
                                        self.send_creative_slots();
                                    }
                                    self.audio.play_button_click();
                                }
                            }
                            return true;
                        }
                    }
                }
                TouchPhase::Moved => {
                    // Direct vertical swipe scrolling inside the Creative catalog grid (Gambar 5).
                    if let Some((sid, start_y, last_y)) = self.android_touch_held.creative_catalog_scroll
                        && sid == touch.id
                    {
                        let step_dy = p_gui[1] - last_y;
                        if step_dy.abs() > 0.25 {
                            let lines = (step_dy / 14.0).clamp(-4.0, 4.0);
                            self.handle_window_event_inner(
                                event_loop,
                                WindowEvent::MouseWheel {
                                    device_id: DeviceId::dummy(),
                                    delta: MouseScrollDelta::LineDelta(0.0, lines),
                                    phase: TouchPhase::Moved,
                                },
                            );
                        }
                        self.android_touch_held.creative_catalog_scroll = Some((sid, start_y, p_gui[1]));
                        return true;
                    }
                    if let Some((gid, start, slot_opt, item_opt, mut lifted, on_right, mut splitting)) =
                        self.android_touch_held.creative_gesture.clone()
                        && gid == touch.id
                    {
                        let dx = p_gui[0] - start[0];
                        let dy = p_gui[1] - start[1];
                        let dist = dx.hypot(dy);
                        if !on_right {
                            // Vertical swipe inside catalog grid scrolls items (Starling on_item_grid behavior).
                            if !lifted && dy.abs() > 6.0 && dy.abs() > dx.abs() * 1.15 {
                                self.android_touch_held.creative_gesture = None;
                                self.android_touch_held.creative_gesture_started = None;
                                self.android_touch_held.creative_gesture_half = false;
                                let lines = (dy / 14.0).clamp(-4.0, 4.0);
                                self.handle_window_event_inner(
                                    event_loop,
                                    WindowEvent::MouseWheel {
                                        device_id: DeviceId::dummy(),
                                        delta: MouseScrollDelta::LineDelta(0.0, lines),
                                        phase: TouchPhase::Moved,
                                    },
                                );
                                self.android_touch_held.creative_catalog_scroll =
                                    Some((gid, start[1], p_gui[1]));
                                return true;
                            }
                            if !lifted && dist > 5.0 && let Some(ref st) = item_opt {
                                let mut full = st.clone();
                                full.count = horizon_client::menu::item_max_stack(
                                    Some(&self.loop_context),
                                    self.items(),
                                    &full,
                                )
                                .max(1);
                                self.carried = Some(full);
                                lifted = true;
                                self.android_touch_held.creative_selected_right = None;
                                self.android_touch_held.creative_selected_right_half = false;
                                if let Some(idx) = slot_opt {
                                    self.android_creative_select_catalog(idx, st.clone());
                                }
                            }
                        } else if let Some(rslot) = self.android_creative_right_slot_at(&scratch, p_gui) {
                            let held_half = self.android_touch_held.creative_gesture_half;
                            let sel_matches_origin = self
                                .android_touch_held
                                .creative_selected_right
                                .is_some_and(|s| Some(s) == slot_opt);
                            let can_split_origin = slot_opt
                                .is_some_and(|o| o < 36 || (100..104).contains(&o));
                            let can_lift_origin = slot_opt.is_some_and(|o| {
                                o < 36 || (100..104).contains(&o) || (560..=564).contains(&o)
                            });
                            if !lifted && !splitting && dist > 5.0 && let Some(orig) = slot_opt {
                                if (sel_matches_origin || held_half) && can_split_origin {
                                    let use_half = held_half
                                        || self.android_touch_held.creative_selected_right_half;
                                    self.android_creative_split_begin(orig, use_half);
                                    lifted = true;
                                    splitting = true;
                                } else if can_lift_origin {
                                    // Strict Starling behavior: dragging an unselected stack (including Armor/Offhand) lifts & floats it immediately.
                                    let before = (orig >= 560).then(|| self.player_equipment());
                                    let taken = get_right_slot_mut(self, orig).and_then(Option::take);
                                    if let Some(st) = taken {
                                        self.carried = Some(st);
                                        lifted = true;
                                        self.android_touch_held.creative_selected_right = None;
                                        self.android_touch_held.creative_selected_right_half = false;
                                        if let Some(before) = before {
                                            self.player_equipment_changed(&before);
                                            self.apply_equipment();
                                        }
                                        if self.remote.is_some() {
                                            self.send_creative_slots();
                                        }
                                    }
                                }
                            }
                            if splitting {
                                self.android_creative_split_add_slot(rslot);
                            }
                        }
                        // Always keep cursor synced with the finger while dragging a floating item (fixes Gambar 1-3!).
                        if lifted && !splitting {
                            self.handle_window_event_inner(
                                event_loop,
                                WindowEvent::CursorMoved {
                                    device_id: DeviceId::dummy(),
                                    position: touch.location,
                                },
                            );
                        }
                        self.android_touch_held.creative_gesture =
                            Some((gid, start, slot_opt, item_opt, lifted, on_right, splitting));
                        return true;
                    }
                }
                TouchPhase::Cancelled => {
                    if self
                        .android_touch_held
                        .creative_catalog_scroll
                        .is_some_and(|(sid, _, _)| sid == touch.id)
                    {
                        self.android_touch_held.creative_catalog_scroll = None;
                        return true;
                    }
                    if let Some((gid, _, slot_opt, _, lifted, on_right, splitting)) =
                        self.android_touch_held.creative_gesture.take()
                        && gid == touch.id
                    {
                        self.android_touch_held.creative_gesture_started = None;
                        self.android_touch_held.creative_gesture_half = false;
                        if splitting {
                            self.android_creative_split_cancel();
                        } else if !on_right && lifted {
                            self.carried = None;
                        } else if on_right
                            && lifted
                            && let Some(orig) = slot_opt
                            && (orig < 36 || (100..104).contains(&orig) || (560..=564).contains(&orig))
                            && self.android_creative_right_stack(orig).is_none()
                            && let Some(c) = self.carried.take()
                        {
                            let before = (orig >= 560).then(|| self.player_equipment());
                            if let Some(dst) = get_right_slot_mut(self, orig) {
                                *dst = Some(c);
                            }
                            if let Some(before) = before {
                                self.player_equipment_changed(&before);
                                self.apply_equipment();
                            }
                            if self.remote.is_some() {
                                self.send_creative_slots();
                            }
                        }
                        self.handle_window_event_inner(
                            event_loop,
                            WindowEvent::CursorMoved {
                                device_id: DeviceId::dummy(),
                                position: winit::dpi::PhysicalPosition::new(-1000.0, -1000.0),
                            },
                        );
                        return true;
                    }
                }
                TouchPhase::Ended => {
                    if self
                        .android_touch_held
                        .creative_catalog_scroll
                        .is_some_and(|(sid, _, _)| sid == touch.id)
                    {
                        self.android_touch_held.creative_catalog_scroll = None;
                        return true;
                    }
                    if let Some((gid, _, slot_opt, item_opt, lifted, on_right, splitting)) =
                        self.android_touch_held.creative_gesture.take()
                        && gid == touch.id
                    {
                        let held_ms = self
                            .android_touch_held
                            .creative_gesture_started
                            .take()
                            .map(|t| t.elapsed().as_millis())
                            .unwrap_or(0);
                        let held_half_live = std::mem::take(&mut self.android_touch_held.creative_gesture_half);
                        let over_trash = near_right_trash(p_gui);
                        let on_catalog = self.android_creative_on_catalog_grid(&scratch, p_gui);
                        let on_right_panel = self.android_creative_on_right_panel(&scratch, p_gui);
                        let on_left_panel = on_catalog || self.android_creative_on_left_panel(&scratch, p_gui);
                        let outside_panels = !on_right_panel && !on_left_panel;
                        if splitting {
                            let spread_slides = self.android_creative_split_commit();
                            if !spread_slides.is_empty() {
                                let now = Instant::now();
                                self.android_touch_held
                                    .creative_right_slides
                                    .retain(|(_, _, _, t)| now.duration_since(*t).as_millis() < 150);
                                for (st, from, to) in spread_slides {
                                    self.android_touch_held
                                        .creative_right_slides
                                        .push((st, from, to, now));
                                }
                            }
                            self.android_touch_held.creative_selected_right = None;
                            self.android_touch_held.creative_selected_right_half = false;
                            return true;
                        }
                        if lifted {
                            self.handle_window_event_inner(
                                event_loop,
                                WindowEvent::CursorMoved {
                                    device_id: DeviceId::dummy(),
                                    position: winit::dpi::PhysicalPosition::new(-1000.0, -1000.0),
                                },
                            );
                        }
                        if !on_right {
                            if !lifted {
                                // Fix 2: if a player inventory slot is selected, tapping the Creative catalog deletes it (Starling parity).
                                if let Some(prev) = self.android_touch_held.creative_selected_right.take() {
                                    self.android_touch_held.creative_selected_right_half = false;
                                    if prev != 200 {
                                        let before = (prev >= 560).then(|| self.player_equipment());
                                        if let Some(s) = get_right_slot_mut(self, prev) {
                                            *s = None;
                                        }
                                        if let Some(before) = before {
                                            self.player_equipment_changed(&before);
                                            self.apply_equipment();
                                        }
                                        if self.remote.is_some() {
                                            self.send_creative_slots();
                                        }
                                    }
                                    self.audio.play_button_click();
                                    return true;
                                }
                                // Simple tap: toggle catalog selection (NO floating stack!).
                                if let (Some(idx), Some(st)) = (slot_opt, item_opt) {
                                    if Self::android_creative_selected_slot() == Some(idx) {
                                        Self::android_creative_clear_selection();
                                    } else {
                                        self.android_creative_select_catalog(idx, st);
                                        self.android_touch_held.creative_selected_right = None;
                                        self.android_touch_held.creative_selected_right_half = false;
                                    }
                                    self.audio.play_button_click();
                                }
                            } else if over_trash || on_catalog {
                                self.carried = None;
                                Self::android_creative_clear_selection();
                            } else if outside_panels {
                                // Fix 1: dragging a catalog item outside both panels throws it into the world.
                                if self.carried.is_some() {
                                    self.click_open_inventory(None, 0, horizon_client::menu::Input::Pickup);
                                    self.carried = None;
                                    if self.remote.is_some() {
                                        self.send_creative_slots();
                                    }
                                    self.audio.play_button_click();
                                }
                                Self::android_creative_clear_selection();
                            } else if let Some(rslot) = self.android_creative_right_slot_at(&scratch, p_gui)
                                && rslot != 200
                            {
                                if let Some(c) = self.carried.take() {
                                    if (560..564).contains(&rslot)
                                        && !super::menu_clicks::armor_slot_accepts(self.items(), &c, rslot)
                                    {
                                        return true;
                                    }
                                    let max_stack = horizon_client::menu::item_max_stack(
                                        Some(&self.loop_context),
                                        self.items(),
                                        &c,
                                    )
                                    .max(1);
                                    let before = (rslot >= 560).then(|| self.player_equipment());
                                    if let Some(target) = get_right_slot_mut(self, rslot) {
                                        match target {
                                            None => *target = Some(c),
                                            Some(ex) if ex.same_item_same_components(&c) => {
                                                ex.count = (ex.count + c.count).min(max_stack);
                                            }
                                            Some(_) => {
                                                // Starling touch_put_back: displaced from catalog drop is discarded.
                                                *target = Some(c);
                                            }
                                        }
                                    }
                                    if let Some(before) = before {
                                        self.player_equipment_changed(&before);
                                        self.apply_equipment();
                                    }
                                    if self.remote.is_some() {
                                        self.send_creative_slots();
                                    }
                                    Self::android_creative_clear_selection();
                                }
                            } else {
                                self.carried = None;
                            }
                            return true;
                        }
                        if lifted {
                            if over_trash || on_catalog {
                                self.carried = None;
                                self.audio.play_button_click();
                                return true;
                            }
                            if outside_panels {
                                // Fix 1: dragging a player item outside both Split Creative panels drops/throws it into the world.
                                if self.carried.is_some() {
                                    self.click_open_inventory(None, 0, horizon_client::menu::Input::Pickup);
                                    if self.remote.is_some() {
                                        self.send_creative_slots();
                                    }
                                    self.audio.play_button_click();
                                }
                                return true;
                            }
                            if let Some(rslot) = self.android_creative_right_slot_at(&scratch, p_gui)
                                && rslot != 200
                            {
                                if (560..564).contains(&rslot)
                                    && let Some(ref c) = self.carried
                                    && !super::menu_clicks::armor_slot_accepts(self.items(), c, rslot)
                                {
                                    if let Some(orig) = slot_opt
                                        && self.android_creative_right_stack(orig).is_none()
                                        && let Some(c) = self.carried.take()
                                        && let Some(src) = get_right_slot_mut(self, orig)
                                    {
                                        *src = Some(c);
                                    }
                                    return true;
                                }
                                let carried_snapshot = self.carried.clone();
                                let carried_max = self.carried.as_ref().map(|c| {
                                    horizon_client::menu::item_max_stack(
                                        Some(&self.loop_context),
                                        self.items(),
                                        c,
                                    )
                                    .max(1)
                                });
                                let before = (rslot >= 560).then(|| self.player_equipment());
                                let mut carried = self.carried.take();
                                if let Some(target) = get_right_slot_mut(self, rslot) {
                                    if let (Some(ex), Some(c)) = (target.as_mut(), carried.as_mut())
                                        && ex.same_item_same_components(c)
                                    {
                                        let max_stack = carried_max.unwrap_or(1);
                                        let add = c.count.min(max_stack.saturating_sub(ex.count));
                                        ex.count += add;
                                        if c.count > add {
                                            c.count -= add;
                                        } else {
                                            carried = None;
                                        }
                                    } else {
                                        std::mem::swap(target, &mut carried);
                                    }
                                }
                                // Return any displaced/remainder item to origin if empty.
                                if let Some(orig) = slot_opt
                                    && carried.is_some()
                                    && self.android_creative_right_stack(orig).is_none()
                                    && let Some(src) = get_right_slot_mut(self, orig)
                                {
                                    *src = carried.take();
                                }
                                self.carried = carried;
                                if let Some(before) = before {
                                    self.player_equipment_changed(&before);
                                    self.apply_equipment();
                                }
                                if let (Some(orig), Some(st)) = (slot_opt, carried_snapshot)
                                    && orig != rslot
                                {
                                    let now = Instant::now();
                                    self.android_touch_held
                                        .creative_right_slides
                                        .retain(|(_, _, _, t)| now.duration_since(*t).as_millis() < 150);
                                    self.android_touch_held
                                        .creative_right_slides
                                        .push((st, orig, rslot, now));
                                }
                                if self.remote.is_some() {
                                    self.send_creative_slots();
                                }
                            } else if let Some(orig) = slot_opt
                                && self.carried.is_some()
                                && self.android_creative_right_stack(orig).is_none()
                            {
                                // Drag released on blank panel area returns cleanly to origin.
                                let before = (orig >= 560).then(|| self.player_equipment());
                                if let Some(c) = self.carried.take()
                                    && let Some(src) = get_right_slot_mut(self, orig)
                                {
                                    *src = Some(c);
                                    if let Some(before) = before {
                                        self.player_equipment_changed(&before);
                                        self.apply_equipment();
                                    }
                                    if self.remote.is_some() {
                                        self.send_creative_slots();
                                    }
                                }
                            }
                            return true;
                        }
                        if let Some(rslot) = slot_opt {
                            let now = Instant::now();
                            // Long-press >= 450ms selects half stack cleanly (NO floating carried item — exact Starling!).
                            if (held_half_live || held_ms >= 450)
                                && self.carried.is_none()
                                && rslot != 200
                                && self.android_creative_right_stack(rslot).is_some_and(|s| s.count > 1)
                            {
                                self.android_touch_held.creative_selected_right = Some(rslot);
                                self.android_touch_held.creative_selected_right_half = true;
                                Self::android_creative_clear_selection();
                                if !held_half_live {
                                    horizon_client_render::android_runtime::vibrate(
                                        horizon_client_input::gamepad::Pulse {
                                            strong: 0.2,
                                            weak: 0.35,
                                            triggers: [0.0; 2],
                                            millis: 25,
                                        },
                                    );
                                }
                                return true;
                            }
                            // Crafting result slot (200): tap takes result into inventory (preserving NBT & crafting remainders).
                            if rslot == 200 {
                                if let Some(res) = self.craft_result() {
                                    let max_stack = horizon_client::menu::item_max_stack(
                                        Some(&self.loop_context),
                                        self.items(),
                                        &res,
                                    )
                                    .max(1);
                                    let mut left = res.count;
                                    let mut placed = false;
                                    for i in 0..36 {
                                        if left == 0 {
                                            break;
                                        }
                                        if let Some(ex) = self.inventory[i].as_mut()
                                            && ex.same_item_same_components(&res)
                                            && ex.count < max_stack
                                        {
                                            let add = left.min(max_stack - ex.count);
                                            ex.count += add;
                                            left -= add;
                                            placed = true;
                                        }
                                    }
                                    if left > 0 {
                                        for i in 0..36 {
                                            if self.inventory[i].is_none() {
                                                let mut st = res.clone();
                                                st.count = left;
                                                self.inventory[i] = Some(st);
                                                left = 0;
                                                placed = true;
                                                break;
                                            }
                                        }
                                    }
                                    if placed && left == 0 {
                                        let remainders: [Option<horizon_client::items::ItemStack>; 4] =
                                            std::array::from_fn(|idx| {
                                                self.craft_grid[idx]
                                                    .as_ref()
                                                    .and_then(|st| self.crafting_remainder(st))
                                            });
                                        for idx in 0..4 {
                                            if let Some(st) = self.craft_grid[idx].as_mut() {
                                                if st.count > 1 {
                                                    st.count -= 1;
                                                    if let Some(mut rem) = remainders[idx].clone() {
                                                        let rmax = self.max_stack(&rem).max(1);
                                                        for islot in self.inventory.iter_mut() {
                                                            if rem.count == 0 {
                                                                break;
                                                            }
                                                            if let Some(ex) = islot.as_mut()
                                                                && ex.same_item_same_components(&rem)
                                                                && ex.count < rmax
                                                            {
                                                                let take = (rmax - ex.count).min(rem.count);
                                                                ex.count += take;
                                                                rem.count -= take;
                                                            }
                                                        }
                                                        if rem.count > 0 {
                                                            for islot in self.inventory.iter_mut() {
                                                                if islot.is_none() {
                                                                    *islot = Some(rem);
                                                                    break;
                                                                }
                                                            }
                                                        }
                                                    }
                                                } else {
                                                    self.craft_grid[idx] = remainders[idx].clone();
                                                }
                                            }
                                        }
                                        if self.remote.is_some() {
                                            self.send_creative_slots();
                                        }
                                        self.audio.play_button_click();
                                    }
                                }
                                self.android_touch_held.creative_selected_right = None;
                                self.android_touch_held.creative_selected_right_half = false;
                                return true;
                            }
                            // In-inventory `↓` Shift button OR Double-tap < 350ms => quick-move + slide diff!
                            let is_double_tap = self
                                .android_touch_held
                                .creative_last_right_tap
                                .is_some_and(|(prev, at)| {
                                    prev == rslot && now.duration_since(at).as_millis() < 350
                                });
                            if (self.android_touch_controls.inventory_shift || is_double_tap)
                                && rslot < 36
                            {
                                let before_inv = self.inventory.clone();
                                self.android_touch_held.creative_last_right_tap = None;
                                self.android_touch_held.creative_selected_right = None;
                                self.android_touch_held.creative_selected_right_half = false;
                                if self.android_creative_quick_move(rslot) {
                                    self.android_touch_held
                                        .creative_right_slides
                                        .retain(|(_, _, _, t)| now.duration_since(*t).as_millis() < 150);
                                    for i in 0..36 {
                                        if i != rslot && self.inventory[i] != before_inv[i]
                                            && let Some(st) = self.inventory[i].clone()
                                        {
                                            self.android_touch_held
                                                .creative_right_slides
                                                .push((st, rslot, i, now));
                                            break;
                                        }
                                    }
                                    self.audio.play_button_click();
                                }
                                return true;
                            }
                            self.android_touch_held.creative_last_right_tap = Some((rslot, now));
                            // Tap slot B while slot A is selected => transfer (half or full), merge up to max_stack, or swap!
                            if let Some(prev) = self.android_touch_held.creative_selected_right.take() {
                                let prev_half = std::mem::take(&mut self.android_touch_held.creative_selected_right_half);
                                if prev == rslot {
                                    return true; // Slow second tap unselects.
                                }
                                if prev != 200
                                    && let Some(src_stack) = self.android_creative_right_stack(prev)
                                {
                                    if (560..564).contains(&rslot)
                                        && !super::menu_clicks::armor_slot_accepts(self.items(), &src_stack, rslot)
                                    {
                                        return true;
                                    }
                                    let max_stack = horizon_client::menu::item_max_stack(
                                        Some(&self.loop_context),
                                        self.items(),
                                        &src_stack,
                                    )
                                    .max(1);
                                    let dst_stack = self.android_creative_right_stack(rslot);
                                    let same = dst_stack
                                        .as_ref()
                                        .is_some_and(|d| d.same_item_same_components(&src_stack));
                                    let before_eq = (prev >= 560 || rslot >= 560)
                                        .then(|| self.player_equipment());
                                    let mut slide_stack: Option<horizon_client::items::ItemStack> = None;
                                    if same || dst_stack.is_none() {
                                        let want = if prev_half {
                                            src_stack.count.div_ceil(2)
                                        } else {
                                            src_stack.count
                                        };
                                        let dst_have = dst_stack.as_ref().map_or(0, |d| d.count);
                                        let add = want.min(max_stack.saturating_sub(dst_have));
                                        if add > 0 {
                                            let mut mv = src_stack.clone();
                                            mv.count = add;
                                            slide_stack = Some(mv.clone());
                                            if let Some(dst) = get_right_slot_mut(self, rslot) {
                                                match dst {
                                                    None => *dst = Some(mv),
                                                    Some(ex) => ex.count += add,
                                                }
                                            }
                                            if let Some(src) = get_right_slot_mut(self, prev) {
                                                if src_stack.count > add {
                                                    if let Some(ex) = src.as_mut() {
                                                        ex.count -= add;
                                                    }
                                                } else {
                                                    *src = None;
                                                }
                                            }
                                        }
                                    } else if !prev_half {
                                        // Full swap of distinct items.
                                        if (560..564).contains(&prev)
                                            && let Some(ref d) = dst_stack
                                            && !super::menu_clicks::armor_slot_accepts(self.items(), d, prev)
                                        {
                                            return true;
                                        }
                                        slide_stack = Some(src_stack.clone());
                                        if let Some(src) = get_right_slot_mut(self, prev) {
                                            *src = dst_stack;
                                        }
                                        if let Some(dst) = get_right_slot_mut(self, rslot) {
                                            *dst = Some(src_stack);
                                        }
                                    }
                                    if let Some(before) = before_eq {
                                        self.player_equipment_changed(&before);
                                        self.apply_equipment();
                                    }
                                    if let Some(st) = slide_stack {
                                        self.android_touch_held
                                            .creative_right_slides
                                            .retain(|(_, _, _, t)| now.duration_since(*t).as_millis() < 150);
                                        self.android_touch_held
                                            .creative_right_slides
                                            .push((st, prev, rslot, now));
                                    }
                                    if self.remote.is_some() {
                                        self.send_creative_slots();
                                    }
                                    self.audio.play_button_click();
                                    return true;
                                }
                            }
                            // Simple tap on non-empty right slot selects it (NO floating item!).
                            if item_opt.is_some() {
                                self.android_touch_held.creative_selected_right = Some(rslot);
                                self.android_touch_held.creative_selected_right_half = false;
                                Self::android_creative_clear_selection();
                                self.audio.play_button_click();
                            }
                            return true;
                        }
                        return true;
                    }
                }
            }
        }

        // 6.6 Universal clean-room Starling SlotTouch for Survival / Containers / non-split Creative.
        if self.slot_touch_active()
            && !self.android_touch_ui.virtual_mouse
        {
            if self.android_handle_slot_touch(event_loop, &scratch, touch, p_gui) {
                return true;
            }
        }

        // 7. Universal vertical touch scrolling + menu touch-to-pointer forwarding
        let recipe_open = self.level.recipe_book.open.iter().any(|&o| o);
        let (cox, coy) = if self.screen == Screen::Creative {
            if self.creative_split_fit(scratch.width) {
                Self::creative_split_origin(&scratch, false)
            } else {
                scratch.centered_origin(Creative::WIDTH, Creative::HEIGHT)
            }
        } else {
            (0.0, 0.0)
        };
        let on_creative_catalog_grid = self.screen == Screen::Creative
            && !self.creative_inventory_open()
            && p_gui[0] >= cox + 8.0
            && p_gui[0] < cox + 8.0 + 9.0 * 18.0
            && p_gui[1] >= coy + 17.0
            && p_gui[1] < coy + 17.0 + if self.creative_split_fit(scratch.width) { 6.0 } else { 5.0 } * 18.0;
        // Allow direct vertical swipe scroll inside the Creative catalog grid (Gambar 5),
        // while keeping background/tabs/gap/right-panel strictly non-scrollable.
        let scrollable_menu = matches!(
            self.screen,
            Screen::Options
                | Screen::Stats
                | Screen::Chat
                | Screen::Friends
                | Screen::Social
                | Screen::ServerLinks
        ) || on_creative_catalog_grid
            || self.title.is_some()
            || recipe_open;
        let on_creative_scrollbar = self.screen == Screen::Creative
            && self
                .creative_screen
                .inside_scrollbar(p_gui[0] - cox, p_gui[1] - coy);
        // Never turn direct drags on scrollbar thumbs or Options sliders into MouseWheel (prevents inverted scroll).
        let on_native_drag = on_creative_scrollbar
            || (self.screen == Screen::Options && self.ui.options.is_dragging_or_scrolling());
        match touch.phase {
            TouchPhase::Started => {
                if self.android_touch_held.ui_touch.is_none() {
                    self.android_touch_held.ui_touch = Some(touch.id);
                    self.android_touch_held.ui_start_x = p_gui[0];
                    self.android_touch_held.ui_screen_mark = self.android_screen_mark();
                    self.android_touch_held.ui_drag_consumed = false;
                    let pre_focused = self.text_field_focused();
                    self.handle_window_event_inner(
                        event_loop,
                        WindowEvent::CursorMoved {
                            device_id: DeviceId::dummy(),
                            position: touch.location,
                        },
                    );
                    self.handle_window_event_inner(
                        event_loop,
                        WindowEvent::MouseInput {
                            device_id: DeviceId::dummy(),
                            state: ElementState::Pressed,
                            button: MouseButton::Left,
                        },
                    );
                    let post_focused = self.text_field_focused();
                    let explicit_editor = self.screen == Screen::Chat
                        || self.sign_edit.is_some()
                        || matches!(self.book, Some(super::books::BookScreen::Edit { .. }));
                    self.android_touch_held.ui_down_on_text_field = explicit_editor
                        || (post_focused && !pre_focused)
                        || (post_focused
                            && self.android_screen_mark()
                                == self.android_touch_held.ui_screen_mark);
                    let started_native_drag = on_creative_scrollbar
                        || (self.screen == Screen::Options
                            && self.ui.options.is_dragging_or_scrolling())
                        || (self.screen == Screen::Creative && self.creative_screen.scrolling);
                    self.android_touch_held.ui_scroll = (scrollable_menu && !started_native_drag)
                        .then_some((touch.id, p_gui[1], p_gui[1], false));
                }
                true
            }
            TouchPhase::Moved => {
                if self.android_touch_held.ui_touch == Some(touch.id) {
                    if on_native_drag
                        || (self.screen == Screen::Creative && self.creative_screen.scrolling)
                    {
                        if let Some((_, _, _, s)) = self.android_touch_held.ui_scroll.take()
                            && s
                        {
                            self.android_touch_held.ui_drag_consumed = true;
                        }
                    } else if let Some((sid, start_y, last_y, mut scrolling)) =
                        self.android_touch_held.ui_scroll
                        && sid == touch.id
                    {
                        let total_dy = p_gui[1] - start_y;
                        let total_dx = (p_gui[0] - self.android_touch_held.ui_start_x).abs();
                        // Only promote to vertical scroll when moving clearly vertically (never hijack horizontal sliders).
                        if !scrolling && total_dy.abs() > 8.0 && total_dy.abs() > total_dx * 1.25 {
                            scrolling = true;
                            self.android_touch_held.ui_drag_consumed = true;
                            // Cancel the pending press so dragging a list never triggers the button underneath.
                            self.handle_window_event_inner(
                                event_loop,
                                WindowEvent::MouseInput {
                                    device_id: DeviceId::dummy(),
                                    state: ElementState::Released,
                                    button: MouseButton::Left,
                                },
                            );
                        }
                        if scrolling {
                            let step_dy = p_gui[1] - last_y;
                            if step_dy.abs() > 0.25 {
                                let lines = (step_dy / 14.0).clamp(-4.0, 4.0);
                                self.handle_window_event_inner(
                                    event_loop,
                                    WindowEvent::MouseWheel {
                                        device_id: DeviceId::dummy(),
                                        delta: MouseScrollDelta::LineDelta(0.0, lines),
                                        phase: TouchPhase::Moved,
                                    },
                                );
                            }
                            self.android_touch_held.ui_scroll =
                                Some((sid, start_y, p_gui[1], true));
                            return true;
                        }
                        self.android_touch_held.ui_scroll =
                            Some((sid, start_y, p_gui[1], false));
                    }
                    self.handle_window_event_inner(
                        event_loop,
                        WindowEvent::CursorMoved {
                            device_id: DeviceId::dummy(),
                            position: touch.location,
                        },
                    );
                }
                true
            }
            TouchPhase::Ended | TouchPhase::Cancelled => {
                if touch.phase == TouchPhase::Cancelled && self.screen == Screen::Creative {
                    self.creative_screen.release();
                }
                if self.android_touch_held.ui_touch == Some(touch.id) {
                    self.android_touch_held.ui_touch = None;
                    let was_scrolling = self
                        .android_touch_held
                        .ui_scroll
                        .take()
                        .is_some_and(|(_, _, _, s)| s)
                        || std::mem::take(&mut self.android_touch_held.ui_drag_consumed);
                    let down_screen = self.android_touch_held.ui_screen_mark;
                    let down_on_field = self.android_touch_held.ui_down_on_text_field;
                    self.android_touch_held.ui_down_on_text_field = false;
                    if !was_scrolling && touch.phase == TouchPhase::Ended {
                        self.handle_window_event_inner(
                            event_loop,
                            WindowEvent::CursorMoved {
                                device_id: DeviceId::dummy(),
                                position: touch.location,
                            },
                        );
                        self.handle_window_event_inner(
                            event_loop,
                            WindowEvent::MouseInput {
                                device_id: DeviceId::dummy(),
                                state: ElementState::Released,
                                button: MouseButton::Left,
                            },
                        );
                        let pin_k_open = self.android_touch_ui.modal_pin
                            && matches!(
                                self.android_touch_ui.custom_input_picker,
                                horizon_client_render::android_touch::PickerStep::Keyboard { .. }
                            );
                        let screen_changed = self.android_screen_mark() != down_screen;
                        let explicit_editor = self.screen == Screen::Chat
                            || self.sign_edit.is_some()
                            || matches!(self.book, Some(super::books::BookScreen::Edit { .. }));
                        let focused = self.text_field_focused();
                        let allow_popup = explicit_editor || (!screen_changed && down_on_field);
                        if focused && allow_popup && !pin_k_open {
                            let initial = self.android_focused_initial_text();
                            let is_multiline = matches!(
                                self.book,
                                Some(super::books::BookScreen::Edit { signing: false, .. })
                            ) || self.dialog_typing_lines();
                            if is_multiline {
                                horizon_client_render::android_runtime::ime_show_multiline(
                                    &initial,
                                );
                            } else {
                                horizon_client_render::android_runtime::ime_show(&initial);
                            }
                            self.ime_allowed = true;
                        } else if (!focused || screen_changed) && self.ime_allowed {
                            horizon_client_render::android_runtime::ime_hide();
                            self.ime_allowed = false;
                        }
                    }
                    // Clear sticky white hover border after lifting finger on menus and inventories.
                    if !self.android_touch_ui.virtual_mouse {
                        self.handle_window_event_inner(
                            event_loop,
                            WindowEvent::CursorMoved {
                                device_id: DeviceId::dummy(),
                                position: winit::dpi::PhysicalPosition::new(-1000.0, -1000.0),
                            },
                        );
                    }
                }
                true
            }
        }
    }

    fn android_apply_menu_action(
        &mut self,
        event_loop: &dyn event_loop::EventLoopCtl,
        action: InGameMenuAction,
    ) {
        let mut save_now = false;
        let mut save_deferred = false;
        let home = Path::new(".");
        match action {
            InGameMenuAction::Close => {}
            InGameMenuAction::ReturnToLauncher => {
                self.android_release_pad_inputs();
                self.android_release_modal_holds(true);
                horizon_client_render::android_runtime::return_to_launcher();
            }
            InGameMenuAction::ForceKill => {
                std::process::exit(0);
            }
            InGameMenuAction::OpenControlEditor => {
                self.android_release_pad_inputs();
                self.android_touch_controls.open_editor();
                self.android_sync_pointer();
            }
            InGameMenuAction::CycleMovementMode => {
                use horizon_client_render::android_touch::Mode;
                let s = &mut self.android_touch_controls.settings;
                s.mode = match s.mode {
                    Mode::Dpad => Mode::Crosshair,
                    Mode::Crosshair => Mode::Tap,
                    Mode::Tap => Mode::Dpad,
                };
                self.android_touch_held.touch_aim = None;
                self.android_touch_controls.clear_world_gesture();
                save_now = true;
            }
            InGameMenuAction::CycleJoystickArea => {
                let s = &mut self.android_touch_controls.settings;
                s.joystick_style.move_area = s.joystick_style.move_area.next();
                save_now = true;
            }
            InGameMenuAction::SelectPreset(preset_id) => {
                let cur_style = self.android_touch_controls.settings.control_style;
                self.android_touch_controls
                    .settings
                    .select_preset(home, cur_style, &preset_id);
                self.android_touch_held.touch_aim = None;
                self.android_touch_controls.clear_world_gesture();
                self.android_touch_ui.refresh_presets_cache(cur_style);
                self.android_sync_pointer();
            }
            InGameMenuAction::CopyPreset {
                source_id,
                name,
                description,
            } => {
                let cur_style = self.android_touch_controls.settings.control_style;
                if let Ok(meta) = horizon_client_render::android_touch::Settings::copy_or_replace_preset_by_name(
                    home,
                    cur_style,
                    &source_id,
                    &name,
                    &description,
                ) {
                    self.android_touch_controls
                        .settings
                        .select_preset(home, cur_style, &meta.id);
                    self.android_touch_ui.refresh_presets_cache(cur_style);
                }
            }
            InGameMenuAction::UpdatePresetMeta {
                id: preset_id,
                name,
                description,
            } => {
                let cur_style = self.android_touch_controls.settings.control_style;
                let _ = self.android_touch_controls.settings.update_preset_meta(
                    home,
                    cur_style,
                    &preset_id,
                    &name,
                    &description,
                );
                self.android_touch_ui.refresh_presets_cache(cur_style);
            }
            InGameMenuAction::ApplyPreset(name) => {
                self.android_touch_controls.settings.apply_preset(name);
                self.android_touch_held.touch_aim = None;
                self.android_touch_controls.clear_world_gesture();
                save_now = true;
                self.android_sync_pointer();
            }
            InGameMenuAction::LoadSavedProfile(idx) => {
                let saved = horizon_client_render::android_touch::Settings::list_profiles(home);
                if let Some(name) = saved.get(idx) {
                    self.android_touch_controls.settings =
                        horizon_client_render::android_touch::Settings::load_profile(home, name);
                    self.android_touch_held.touch_aim = None;
                    self.android_touch_controls.clear_world_gesture();
                    self.android_sync_pointer();
                }
            }
            InGameMenuAction::PresetVisibilityAll => {
                self.android_touch_controls
                    .settings
                    .apply_visibility_preset_all();
                save_now = true;
            }
            InGameMenuAction::EditPresetField(description) => {
                if let Some(dlg) = self.android_touch_ui.preset_dialog.as_mut() {
                    dlg.editing_desc = description;
                    let text = if description {
                        dlg.desc_input.clone()
                    } else {
                        dlg.name_input.clone()
                    };
                    horizon_client_render::android_runtime::ime_show(&text);
                    self.ime_allowed = true;
                }
            }
            InGameMenuAction::OpenLogs => {
                if !horizon_client_render::android_runtime::open_documents("reports") {
                    self.chat_line(horizon_client::text::Text::literal(
                        "Logs are stored in the Horizon game folder's logs/ directory.",
                    ));
                }
            }
            InGameMenuAction::SetKeyboardModalOpacity(val) => {
                self.android_touch_controls.settings.keyboard_modal_opacity = val.clamp(0.10, 1.0);
                save_deferred = true;
            }
            InGameMenuAction::SetMouseModalOpacity(val) => {
                self.android_touch_controls.settings.mouse_modal_opacity = val.clamp(0.10, 1.0);
                save_deferred = true;
            }
            InGameMenuAction::SetFloatingButtonsOpacity(val) => {
                self.android_touch_controls
                    .settings
                    .floating_buttons_opacity = val.clamp(0.10, 1.0);
                save_deferred = true;
            }
            InGameMenuAction::SetModalAutoClose(auto_close) => {
                self.android_touch_controls.settings.modal_auto_close = auto_close;
                save_now = true;
            }
            InGameMenuAction::SetModalHold(on) => {
                if !on {
                    let keys: Vec<KeyCode> =
                        self.android_touch_held.latched_keys.drain().collect();
                    for k in keys {
                        self.physical_keys.remove(&k);
                        let _ = self.debug_key(k, horizon_client::debug_keys::KeyAction::Release);
                        self.android_set_toggle_key(k, false);
                    }
                    let btns: Vec<MouseButton> =
                        self.android_touch_held.latched_mouse.drain().collect();
                    for b in btns {
                        let _ = self.play_mouse(b, false);
                    }
                }
            }
            InGameMenuAction::SetModalPin(on) => {
                if on
                    && matches!(
                        self.android_touch_ui.custom_input_picker,
                        horizon_client_render::android_touch::PickerStep::Keyboard { .. }
                    )
                {
                    horizon_client_render::android_runtime::ime_hide();
                    self.ime_allowed = false;
                }
            }
            InGameMenuAction::SetCustomInputHeld(token, down) => {
                self.android_set_custom_input_held(event_loop, &token, down);
            }
            InGameMenuAction::SetControlStyle(style) => {
                self.android_release_pad_inputs();
                self.android_touch_controls.settings.control_style = style;
                save_now = true;
                self.android_sync_pointer();
            }
            InGameMenuAction::ToggleSplitTouch => {
                let s = &mut self.android_touch_controls.settings;
                s.split_controls = !s.split_controls;
                self.android_touch_held.touch_aim = None;
                self.android_touch_controls.clear_world_gesture();
                save_now = true;
            }
            InGameMenuAction::ToggleInvertY => {
                let s = &mut self.android_touch_controls.settings;
                s.invert_y = !s.invert_y;
                save_now = true;
            }
            InGameMenuAction::ToggleLeftHanded => {
                let s = &mut self.android_touch_controls.settings;
                s.left_handed = !s.left_handed;
                save_now = true;
            }
            InGameMenuAction::ToggleGyro => {
                let s = &mut self.android_touch_controls.settings;
                s.gyroscope = !s.gyroscope;
                save_now = true;
            }
            InGameMenuAction::ToggleVirtualMouse => {
                let s = &mut self.android_touch_controls.settings;
                s.virtual_mouse_enabled = !s.virtual_mouse_enabled;
                self.android_touch_ui.pointer_off = !s.virtual_mouse_enabled;
                self.android_touch_ui.goy_in_game_mouse =
                    s.virtual_mouse_enabled && !self.pad_in_menu();
                self.android_sync_pointer();
                save_now = true;
            }
            InGameMenuAction::ToggleSprintMode => {
                let s = &mut self.android_touch_controls.settings;
                let next = !s.sprint_toggle;
                s.sprint_toggle = next;
                s.toggle_sprint = next;
                save_now = true;
            }
            InGameMenuAction::ToggleInventoryControls => {
                let s = &mut self.android_touch_controls.settings;
                s.inventory_controls = !s.inventory_controls;
                save_now = true;
            }
            InGameMenuAction::ToggleVibrate => {
                let s = &mut self.android_touch_controls.settings;
                s.vibrate = !s.vibrate;
                save_now = true;
            }
            InGameMenuAction::ToggleAutoJump => {
                let s = &mut self.android_touch_controls.settings;
                s.auto_jump = !s.auto_jump;
                self.settings.auto_jump = s.auto_jump;
                self.settings.save(&Game::options_path());
                save_now = true;
            }
            InGameMenuAction::ToggleGameAnimations => {
                let s = &mut self.android_touch_controls.settings;
                s.disable_game_animations = !s.disable_game_animations;
                self.settings.view_bobbing = !s.disable_game_animations;
                self.settings.save(&Game::options_path());
                save_now = true;
            }
            InGameMenuAction::ToggleModZoom => {
                let s = &mut self.android_touch_controls.settings;
                s.mod_zoom_enabled = !s.mod_zoom_enabled;
                if !s.mod_zoom_enabled {
                    self.android_touch_ui.zoom_active = false;
                }
                save_now = true;
            }
            InGameMenuAction::CycleModZoomFov => {
                let s = &mut self.android_touch_controls.settings;
                let cur = s.mod_zoom_fov.round() as i32;
                s.mod_zoom_fov = match cur {
                    0..=18 => 25.0,
                    19..=27 => 30.0,
                    28..=38 => 45.0,
                    _ => 15.0,
                };
                save_now = true;
            }
            InGameMenuAction::ToggleModMinimap => {
                let s = &mut self.android_touch_controls.settings;
                s.mod_minimap_enabled = !s.mod_minimap_enabled;
                save_now = true;
            }
            InGameMenuAction::CycleModMinimapSize => {
                let s = &mut self.android_touch_controls.settings;
                let cur = s.mod_minimap_size.round() as i32;
                s.mod_minimap_size = match cur {
                    0..=60 => 68.0,
                    61..=76 => 84.0,
                    77..=92 => 100.0,
                    _ => 56.0,
                };
                save_now = true;
            }
            InGameMenuAction::ToggleModSmartF3 => {
                let s = &mut self.android_touch_controls.settings;
                s.mod_smart_f3_enabled = !s.mod_smart_f3_enabled;
                save_now = true;
            }
            InGameMenuAction::ToggleCreativeOneTapStack => {
                let s = &mut self.android_touch_controls.settings;
                s.creative_one_tap_stack = !s.creative_one_tap_stack;
                save_now = true;
            }
            InGameMenuAction::SetTouchSensitivity(v) => {
                self.android_touch_controls.settings.sensitivity = v.clamp(0.1, 4.0);
                save_deferred = true;
            }
            InGameMenuAction::StepTouchSensitivity(dir) => {
                let s = &mut self.android_touch_controls.settings;
                s.sensitivity = (s.sensitivity + dir as f32 * 0.1).clamp(0.1, 4.0);
                save_now = true;
            }
            InGameMenuAction::SetVirtualMouseSpeed(v) => {
                self.android_touch_controls
                    .settings
                    .virtual_mouse_sensitivity = v.clamp(0.25, 3.0);
                save_deferred = true;
            }
            InGameMenuAction::StepVirtualMouseSpeed(dir) => {
                let s = &mut self.android_touch_controls.settings;
                s.virtual_mouse_sensitivity =
                    (s.virtual_mouse_sensitivity + dir as f32 * 0.25).clamp(0.25, 3.0);
                save_now = true;
            }
            InGameMenuAction::SetVirtualMousePointerSize(v) => {
                self.android_touch_controls
                    .settings
                    .virtual_mouse_pointer_scale = v.clamp(0.5, 2.0);
                save_deferred = true;
            }
            InGameMenuAction::SetGyroSensitivity(v) => {
                self.android_touch_controls.settings.gyro_sensitivity = v.clamp(0.1, 3.0);
                save_deferred = true;
            }
            InGameMenuAction::StepGyroSensitivity(dir) => {
                let s = &mut self.android_touch_controls.settings;
                s.gyro_sensitivity = (s.gyro_sensitivity + dir as f32 * 0.1).clamp(0.1, 3.0);
                save_now = true;
            }
            InGameMenuAction::SetButtonScale(v) => {
                self.android_touch_controls.settings.button_scale = v.clamp(0.5, 2.0);
                save_deferred = true;
            }
            InGameMenuAction::StepButtonScale(dir) => {
                let s = &mut self.android_touch_controls.settings;
                s.button_scale = (s.button_scale + dir as f32 * 0.05).clamp(0.5, 2.0);
                save_now = true;
            }
            InGameMenuAction::SetResolutionScale(pct) => {
                let pct = pct.clamp(50, 100);
                self.android_touch_controls.settings.resolution_scale_percent = pct;
                self.settings.horizon.resolution_scale = pct;
                if let Some(r) = self.renderer.as_mut() {
                    let scale = frame_autotune::world_scale(
                        &self.settings.horizon,
                        &self.dynamic_resolution,
                    );
                    frame_autotune::apply_world_post(r, &self.settings.horizon, scale);
                }
                self.settings.horizon.save(&Self::game_dir());
                save_deferred = true;
            }
            InGameMenuAction::OpenKeyboard => {
                if !self.pad_in_menu() && self.player.is_some() {
                    self.open_chat_method("");
                }
                let initial = self.android_focused_initial_text();
                let is_multiline = matches!(
                    self.book,
                    Some(super::books::BookScreen::Edit { signing: false, .. })
                ) || self.dialog_typing_lines();
                if is_multiline {
                    horizon_client_render::android_runtime::ime_show_multiline(&initial);
                } else {
                    horizon_client_render::android_runtime::ime_show(&initial);
                }
                self.ime_allowed = true;
            }
            InGameMenuAction::TriggerKey(key) => {
                self.android_tap_key(event_loop, key);
            }
            InGameMenuAction::SendCustomInput(token) => {
                self.android_send_custom_input(event_loop, &token);
            }
        }
        if save_now {
            self.android_touch_held.dirty_save = false;
            let _ = self.android_touch_controls.settings.save();
        } else if save_deferred {
            self.android_touch_held.dirty_save = true;
        }
    }

    fn android_send_custom_input(
        &mut self,
        event_loop: &dyn event_loop::EventLoopCtl,
        token: &str,
    ) {
        if token == "mouse.virtual.toggle" {
            let in_menu = self.pad_in_menu();
            let s = &mut self.android_touch_controls.settings;
            if in_menu || !s.virtual_mouse_enabled {
                s.virtual_mouse_enabled = !s.virtual_mouse_enabled;
                self.android_touch_ui.pointer_off = !s.virtual_mouse_enabled;
                self.android_touch_ui.goy_in_game_mouse =
                    s.virtual_mouse_enabled && !in_menu;
                let _ = s.save();
            } else {
                self.android_touch_ui.goy_in_game_mouse =
                    !self.android_touch_ui.goy_in_game_mouse;
            }
            self.android_sync_pointer();
            return;
        }
        if token == "mouse.look" {
            return;
        }
        if token == "mouse.scroll.up" || token == "key.mouse.scroll_up" {
            if !self.pad_in_menu() && self.player.is_some() {
                let next = horizon_client::mouse::ScrollWheelHandler::next_selection(
                    1.0,
                    self.selected as i32,
                    9,
                );
                self.selected = next as usize;
            } else {
                self.handle_window_event_inner(
                    event_loop,
                    WindowEvent::MouseWheel {
                        device_id: DeviceId::dummy(),
                        delta: MouseScrollDelta::LineDelta(0.0, 1.0),
                        phase: TouchPhase::Moved,
                    },
                );
            }
            return;
        }
        if token == "mouse.scroll.down" || token == "key.mouse.scroll_down" {
            if !self.pad_in_menu() && self.player.is_some() {
                let next = horizon_client::mouse::ScrollWheelHandler::next_selection(
                    -1.0,
                    self.selected as i32,
                    9,
                );
                self.selected = next as usize;
            } else {
                self.handle_window_event_inner(
                    event_loop,
                    WindowEvent::MouseWheel {
                        device_id: DeviceId::dummy(),
                        delta: MouseScrollDelta::LineDelta(0.0, -1.0),
                        phase: TouchPhase::Moved,
                    },
                );
            }
            return;
        }
        let resolved = if let Some(mapping) = token.strip_prefix("action:") {
            if mapping == "key.sneak" {
                self.android_touch_held.modal_sneak = !self.android_touch_held.modal_sneak;
                let down = self.android_touch_held.modal_sneak;
                self.android_set_toggle_key(KeyCode::ShiftLeft, down);
                return;
            }
            if mapping == "key.sprint" {
                self.android_touch_held.modal_sprint = !self.android_touch_held.modal_sprint;
                let down = self.android_touch_held.modal_sprint;
                self.android_set_toggle_key(KeyCode::ControlLeft, down);
                return;
            }
            horizon_client::keybinds::KeyBinds::default_of(mapping)
        } else {
            token
        };
        if let Some(button) = horizon_client::keybinds::mouse_button(resolved) {
            if !self.pad_in_menu() && self.player.is_some() {
                let _ = self.play_mouse(button, true);
                self.android_touch_held
                    .modal_mouse
                    .push((button, Instant::now() + MODAL_HOLD_DURATION));
            } else {
                for state in [ElementState::Pressed, ElementState::Released] {
                    self.handle_window_event_inner(
                        event_loop,
                        WindowEvent::MouseInput {
                            device_id: DeviceId::dummy(),
                            state,
                            button,
                        },
                    );
                }
            }
            return;
        }
        if let Some(key) = horizon_client::keybinds::key_code(resolved) {
            self.android_tap_key(event_loop, key);
        }
    }

    fn android_set_custom_input_held(
        &mut self,
        _event_loop: &dyn event_loop::EventLoopCtl,
        token: &str,
        down: bool,
    ) {
        let resolved = token
            .strip_prefix("action:")
            .map_or(token, |m| horizon_client::keybinds::KeyBinds::default_of(m));
        if let Some(button) = horizon_client::keybinds::mouse_button(resolved) {
            if down {
                self.android_touch_held.latched_mouse.insert(button);
            } else {
                self.android_touch_held.latched_mouse.remove(&button);
            }
            if !self.pad_in_menu() && self.player.is_some() {
                let _ = self.play_mouse(button, down);
            }
            return;
        }
        if let Some(key) = horizon_client::keybinds::key_code(resolved) {
            if down {
                self.android_touch_held.latched_keys.insert(key);
                self.physical_keys.insert(key);
                let _ = self.debug_key(key, horizon_client::debug_keys::KeyAction::Press);
                if matches!(key, KeyCode::ShiftLeft | KeyCode::ShiftRight) {
                    self.android_touch_held.modal_sneak = true;
                } else if matches!(key, KeyCode::ControlLeft | KeyCode::ControlRight) {
                    self.android_touch_held.modal_sprint = true;
                }
                if !self.pad_in_menu() && self.player.is_some() {
                    self.android_set_toggle_key(key, true);
                }
            } else {
                self.android_touch_held.latched_keys.remove(&key);
                self.physical_keys.remove(&key);
                let _ = self.debug_key(key, horizon_client::debug_keys::KeyAction::Release);
                if matches!(key, KeyCode::ShiftLeft | KeyCode::ShiftRight) {
                    self.android_touch_held.modal_sneak = false;
                } else if matches!(key, KeyCode::ControlLeft | KeyCode::ControlRight) {
                    self.android_touch_held.modal_sprint = false;
                }
                if !self.pad_in_menu() && self.player.is_some() {
                    self.android_set_toggle_key(key, false);
                }
            }
        }
    }

    fn android_tap_key(
        &mut self,
        event_loop: &dyn event_loop::EventLoopCtl,
        key: KeyCode,
    ) {
        if self.text_field_focused()
            && matches!(key, KeyCode::ShiftLeft | KeyCode::ShiftRight)
        {
            self.android_touch_held.modal_shift_once =
                !self.android_touch_held.modal_shift_once;
            return;
        }
        let shift = self.has_shift_down()
            || self.android_touch_held.modal_shift_once
            || self.android_touch_held.latched_keys.contains(&KeyCode::ShiftLeft)
            || self.android_touch_held.latched_keys.contains(&KeyCode::ShiftRight);
        if self.text_field_focused() {
            match key {
                KeyCode::Backspace => {
                    let _ = self.text_entry(super::text_entry::TextEntry::Backspace);
                    return;
                }
                KeyCode::Enter | KeyCode::NumpadEnter => {
                    self.android_touch_held.modal_shift_once = false;
                    let _ = self.text_entry(super::text_entry::TextEntry::Enter);
                    return;
                }
                KeyCode::Delete
                | KeyCode::ArrowLeft
                | KeyCode::ArrowRight
                | KeyCode::ArrowUp
                | KeyCode::ArrowDown
                | KeyCode::Home
                | KeyCode::End
                | KeyCode::Tab => {
                    if self.screen == Screen::Chat && self.title.is_none() {
                        self.chat_key_code(key, None);
                    } else if self.title_input_active()
                        && matches!(
                            key,
                            KeyCode::Delete
                                | KeyCode::ArrowLeft
                                | KeyCode::ArrowRight
                                | KeyCode::Home
                                | KeyCode::End
                        )
                        && self.title.as_mut().is_some_and(|t| t.has_caret_field())
                    {
                        self.title_caret_key(key);
                    } else if self.title_input_active()
                        && matches!(
                            key,
                            KeyCode::ArrowUp
                                | KeyCode::ArrowDown
                                | KeyCode::ArrowLeft
                                | KeyCode::ArrowRight
                        )
                    {
                        let batch = self.android_gui_batch();
                        if let Some(t) = self.title.as_mut() {
                            t.arrow_key(key, (batch.width, batch.height), shift);
                        }
                    } else if self.title_input_active() && key == KeyCode::Tab {
                        let batch = self.android_gui_batch();
                        if let Some(t) = self.title.as_mut() {
                            t.tab_dir(shift, (batch.width, batch.height));
                        }
                    } else {
                        let _ = self.key_pressed(key, key);
                    }
                    return;
                }
                KeyCode::Escape => {
                    self.android_touch_held.modal_shift_once = false;
                    let _ = self.pad_back();
                    return;
                }
                _ => {
                    if let Some(ch) = keycode_to_char_simple(key, shift) {
                        self.android_touch_held.modal_shift_once = false;
                        let s = ch.to_string();
                        self.ime_commit(&s);
                        return;
                    }
                }
            }
        }
        if self.title_input_active() {
            let batch = self.android_gui_batch();
            let (w, h) = (batch.width, batch.height);
            match key {
                KeyCode::Backspace
                | KeyCode::Delete
                | KeyCode::ArrowLeft
                | KeyCode::ArrowRight
                | KeyCode::Home
                | KeyCode::End
                    if self.title.as_mut().is_some_and(|t| t.has_caret_field()) =>
                {
                    self.title_caret_key(key);
                    return;
                }
                KeyCode::Backspace => {
                    self.title_edit(None, true);
                    return;
                }
                KeyCode::Enter | KeyCode::NumpadEnter => {
                    let (action, sound) = self
                        .title
                        .as_mut()
                        .map_or((horizon_client::title::Action::None, false), |t| {
                            t.confirm_key_size((w, h))
                        });
                    self.save_title_options();
                    if sound {
                        self.audio.play_button_click();
                    }
                    let _ = self.title_action(event_loop, action);
                    return;
                }
                KeyCode::ArrowUp | KeyCode::ArrowDown | KeyCode::ArrowLeft | KeyCode::ArrowRight => {
                    if let Some(t) = self.title.as_mut() {
                        t.arrow_key(key, (w, h), shift);
                    }
                    return;
                }
                KeyCode::Tab => {
                    if let Some(t) = self.title.as_mut() {
                        t.tab_dir(shift, (w, h));
                    }
                    return;
                }
                KeyCode::Escape => {
                    if let Some(t) = self.title.as_mut() {
                        t.escape();
                        let _ = self.reopen_data_packs(event_loop);
                    }
                    self.save_title_options();
                    return;
                }
                _ => {}
            }
        }
        // Toggleable modifiers when tapped from K/M modal in-world.
        if !self.pad_in_menu() && self.player.is_some() {
            if matches!(key, KeyCode::ShiftLeft | KeyCode::ShiftRight) {
                self.android_touch_held.modal_sneak = !self.android_touch_held.modal_sneak;
                let down = self.android_touch_held.modal_sneak;
                self.android_set_toggle_key(KeyCode::ShiftLeft, down);
                return;
            }
            if matches!(key, KeyCode::ControlLeft | KeyCode::ControlRight) {
                self.android_touch_held.modal_sprint = !self.android_touch_held.modal_sprint;
                let down = self.android_touch_held.modal_sprint;
                self.android_set_toggle_key(KeyCode::ControlLeft, down);
                return;
            }
            // Holdable movement/action keys get a timed 220ms hold so Minecraft's 20Hz tick sees them.
            if matches!(
                key,
                KeyCode::KeyW
                    | KeyCode::KeyA
                    | KeyCode::KeyS
                    | KeyCode::KeyD
                    | KeyCode::Space
                    | KeyCode::Tab
                    | KeyCode::ArrowUp
                    | KeyCode::ArrowDown
                    | KeyCode::ArrowLeft
                    | KeyCode::ArrowRight
            ) {
                self.physical_keys.insert(key);
                let _ = self.mapped_key(key, true, false, key, Source::Pad);
                self.android_touch_held
                    .modal_keys
                    .push((key, Instant::now() + MODAL_HOLD_DURATION));
                return;
            }
        }
        // Route F1-F12 and F3+* debug/screenshot shortcuts (chunk borders F3+G, hitboxes F3+B, F2, F3, etc.)
        self.physical_keys.insert(key);
        if self.screenshot_shortcut(key, false) {
            self.physical_keys.remove(&key);
            return;
        }
        let debug_handled = self.debug_key(key, horizon_client::debug_keys::KeyAction::Press);
        let _ = self.debug_key(key, horizon_client::debug_keys::KeyAction::Release);
        if !debug_handled {
            let _ = self.key_pressed(key, key);
        }
        if !self.android_touch_held.latched_keys.contains(&key) {
            self.physical_keys.remove(&key);
        }
        // Auto-open Android soft keyboard when Chat is opened from the K/M modal,
        // EXCEPT when Pin mode is active on the K modal (type directly with K!).
        let pin_k_open = self.android_touch_ui.modal_pin
            && matches!(
                self.android_touch_ui.custom_input_picker,
                horizon_client_render::android_touch::PickerStep::Keyboard { .. }
            );
        if self.screen == Screen::Chat && self.title.is_none() && !pin_k_open {
            let initial = self.android_focused_initial_text();
            horizon_client_render::android_runtime::ime_show(&initial);
            self.ime_allowed = true;
        }
    }

    fn write_skin_json_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let tmp = path.with_file_name(format!(
            ".{}.tmp-{}",
            path.file_name().and_then(|n| n.to_str()).unwrap_or("skin"),
            std::process::id()
        ));
        let res = (|| -> std::io::Result<()> {
            use std::io::Write;
            let mut f = std::fs::File::create(&tmp)?;
            f.write_all(bytes)?;
            f.sync_all()?;
            drop(f);
            std::fs::rename(&tmp, path)?;
            Ok(())
        })();
        if res.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        res
    }

    /// Loads persisted skin/cape/Ely.by preferences once from `skins/selection.json`.
    fn ensure_skin_prefs_loaded(&mut self) {
        if self.android_touch_held.skin_prefs_loaded {
            return;
        }
        self.android_touch_held.skin_prefs_loaded = true;
        let path = Self::game_dir().join("skins/selection.json");
        if let Ok(bytes) = std::fs::read(&path)
            && let Ok(val) = serde_json::from_slice::<serde_json::Value>(&bytes)
        {
            self.android_touch_held.skin_selected = val
                .get("skin")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            self.android_touch_held.skin_model_slim = val
                .get("slim")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            self.android_touch_held.skin_ely_enabled = val
                .get("ely_enabled")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            self.android_touch_held.skin_cape_mode = val
                .get("cape_mode")
                .and_then(|v| v.as_u64())
                .map(|v| (v as u8).min(2))
                .unwrap_or(0);
            self.android_touch_held.skin_cape_selected = val
                .get("cape")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            self.apply_selected_skin();
            self.apply_selected_cape();
        }
    }

    fn save_skin_prefs(&mut self) {
        let path = Self::game_dir().join("skins/selection.json");
        let val = serde_json::json!({
            "skin": self.android_touch_held.skin_selected,
            "slim": self.android_touch_held.skin_model_slim,
            "ely_enabled": self.android_touch_held.skin_ely_enabled,
            "cape_mode": self.android_touch_held.skin_cape_mode,
            "cape": self.android_touch_held.skin_cape_selected,
        });
        if let Ok(bytes) = serde_json::to_vec_pretty(&val)
            && let Err(e) = Self::write_skin_json_atomic(&path, &bytes)
        {
            log::warn!("Horizon Android: failed to save skin selection: {e}");
        }
        let ely_path = Self::game_dir().join("assets/skins/elyby.json");
        if let Ok(ely_bytes) = serde_json::to_vec_pretty(&serde_json::json!({
            "enabled": self.android_touch_held.skin_ely_enabled
        })) {
            let _ = Self::write_skin_json_atomic(&ely_path, &ely_bytes);
        }
    }

    fn apply_selected_skin(&mut self) {
        let Some(name) = self.android_touch_held.skin_selected.clone() else {
            horizon_client::skins::set_offline_skin_override(Some(None));
            self.android_touch_held.skin_status = None;
            return;
        };
        let path = Self::game_dir().join("skins").join(&name);
        let bytes = match std::fs::read(&path) {
            Ok(b) => b,
            Err(e) => {
                self.android_touch_held.skin_status = Some(format!("Skin read error: {e}"));
                return;
            }
        };
        let (w, h, rgba) = match horizon_client::skins::decode_png_checked(&bytes, true) {
            Ok(d) => d,
            Err(e) => {
                self.android_touch_held.skin_status = Some(format!("Invalid skin PNG: {e}"));
                return;
            }
        };
        let Some(processed) = horizon_client::skins::process_skin(w, h, &rgba) else {
            self.android_touch_held.skin_status =
                Some("Skin must be 64x64 or 64x32 PNG.".to_owned());
            return;
        };
        let slim = self.android_touch_held.skin_model_slim;
        horizon_client::skins::set_offline_skin_override(Some(Some((processed, slim))));
        if let Some(m) = self.player_model.as_mut() {
            m.slim = slim;
        }
        self.android_touch_held.skin_status = Some(format!("Applied: {name}"));
    }

    fn apply_selected_cape(&mut self) {
        match self.android_touch_held.skin_cape_mode {
            1 => {
                horizon_client::skins::set_offline_cape_override(Some(None));
                self.settings
                    .file
                    .set("modelPart_cape", horizon_client::options_file::V::Bool(false));
                self.settings.save(&Self::options_path());
                self.apply_settings();
                self.android_touch_held.skin_status = Some("Cape hidden.".to_owned());
            }
            2 if self.android_touch_held.skin_cape_selected.is_some() => {
                let name = self
                    .android_touch_held
                    .skin_cape_selected
                    .clone()
                    .unwrap_or_default();
                let path = Self::game_dir().join("skins").join(&name);
                match std::fs::read(&path)
                    .map_err(|e| e.to_string())
                    .and_then(|b| horizon_client::skins::decode_png_checked(&b, false))
                    .and_then(|(w, h, rgba)| {
                        horizon_client::skins::process_cape(w, h, &rgba)
                            .ok_or_else(|| "Invalid cape size.".to_owned())
                    }) {
                    Ok(processed) => {
                        horizon_client::skins::set_offline_cape_override(Some(Some(processed)));
                        self.settings
                            .file
                            .set("modelPart_cape", horizon_client::options_file::V::Bool(true));
                        self.settings.save(&Self::options_path());
                        self.apply_settings();
                        self.android_touch_held.skin_status = Some(format!("Cape: {name}"));
                    }
                    Err(e) => {
                        self.android_touch_held.skin_status = Some(format!("Cape error: {e}"));
                    }
                }
            }
            _ => {
                horizon_client::skins::set_offline_cape_override(None);
                self.settings
                    .file
                    .set("modelPart_cape", horizon_client::options_file::V::Bool(true));
                self.settings.save(&Self::options_path());
                self.apply_settings();
                self.android_touch_held.skin_status = None;
            }
        }
    }

    /// Ensures the local `skins/*.png` list is populated once per session or on folder open.
    fn ensure_skin_files_loaded(&mut self) {
        self.ensure_skin_prefs_loaded();
        if self.android_touch_held.skin_saved_loaded {
            return;
        }
        self.android_touch_held.skin_saved_loaded = true;
        let dir = Self::game_dir().join("skins");
        let mut names = Vec::new();
        if let Ok(rd) = std::fs::read_dir(&dir) {
            for entry in rd.flatten() {
                let p = entry.path();
                if p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("png"))
                    && let Some(n) = p.file_name().and_then(|s| s.to_str())
                {
                    names.push(n.to_owned());
                }
            }
        }
        names.sort();
        self.android_touch_held.skin_saved_label = if names.is_empty() {
            "No saved skins. Import a 64x64 or 64x32 PNG.".to_owned()
        } else {
            format!("Saved skins ({}): tap a file below.", names.len())
        };
        self.android_touch_held.skin_saved_files = names;
    }

    /// Exact Starling 2-column geometry for `Skin Customization` (`e9a1wd.jpg`).
    fn starling_skin_geo(w: f32, h: f32) -> (f32, f32, f32, f32, [f32; 4]) {
        let total = (w - 26.0).min(480.0).max(220.0);
        let preview = (total * 0.33).floor().max(64.0);
        let left = ((w - total) * 0.5).max(4.0);
        let right_w = (total - preview - 12.0).max(120.0);
        let right_x = left + preview + 12.0;
        let bottom = (h - 59.0).max(60.0);
        (left, preview, right_x, right_w, [left, 33.0, left + preview, bottom])
    }

    fn draw_skin_btn(
        hud: &mut HudBatch,
        atlas: &horizon_client::hud::HudAtlas,
        rect: [f32; 4],
        label: &str,
        text_color: u32,
        enabled: bool,
    ) {
        use horizon_client::hud::rgba;
        let [bx, by, bw, bh] = rect;
        hud.fill(atlas, bx, by, bw, bh, rgba(0, 0, 0, 255));
        if enabled {
            hud.fill(atlas, bx + 1.0, by + 1.0, bw - 2.0, bh - 2.0, rgba(0x6F, 0x6F, 0x6F, 255));
            hud.fill(atlas, bx + 1.0, by + 1.0, bw - 2.0, 1.0, rgba(0xAA, 0xAA, 0xAA, 255));
            hud.fill(atlas, bx + 1.0, by + 1.0, 1.0, bh - 2.0, rgba(0xAA, 0xAA, 0xAA, 255));
            hud.fill(atlas, bx + 1.0, by + bh - 2.0, bw - 2.0, 1.0, rgba(0x55, 0x55, 0x55, 255));
            hud.fill(atlas, bx + bw - 2.0, by + 1.0, 1.0, bh - 2.0, rgba(0x55, 0x55, 0x55, 255));
        } else {
            hud.fill(atlas, bx + 1.0, by + 1.0, bw - 2.0, bh - 2.0, rgba(0x28, 0x28, 0x28, 255));
            hud.fill(atlas, bx + 1.0, by + 1.0, bw - 2.0, 1.0, rgba(0x45, 0x45, 0x45, 255));
        }
        let max_chars = ((bw - 8.0) / 5.5).max(4.0) as usize;
        let shown: String = label.chars().take(max_chars).collect();
        let tw = HudBatch::text_width(atlas, &shown);
        let col = if enabled { text_color } else { rgba(0x90, 0x90, 0x90, 255) };
        hud.text(
            atlas,
            &shown,
            bx + ((bw - tw) * 0.5).max(3.0),
            by + (bh - 8.0) * 0.5,
            col,
            enabled,
        );
    }

    /// Exact Starling 2-column `Skin Customization` screen (`e9a1wd.jpg`).
    fn draw_starling_skin_screen(&mut self, hud: &mut HudBatch) {
        use horizon_client::hud::rgba;
        self.ensure_skin_files_loaded();
        let (w, h) = (hud.width, hud.height);
        let (left, preview, right_x, right_w, pr) = Self::starling_skin_geo(w, h);

        // Clean opaque dark backdrop covering the page cleanly (no vanilla Page::Skin leak).
        hud.fill(&self.gui.atlas, 0.0, 0.0, w, h, rgba(14, 14, 14, 240));
        hud.fill(&self.gui.atlas, 0.0, 31.0, w, 1.0, rgba(110, 110, 110, 180));
        hud.fill(&self.gui.atlas, 0.0, h - 32.0, w, 1.0, rgba(110, 110, 110, 180));

        let now = Instant::now();
        let dt = self
            .android_touch_held
            .skin_last_frame
            .map_or(0.0, |prev| now.saturating_duration_since(prev).as_secs_f32().min(0.1));
        self.android_touch_held.skin_last_frame = Some(now);
        if self.android_touch_held.skin_auto_rotate && self.android_touch_held.skin_yaw_drag.is_none() {
            self.android_touch_held.skin_yaw =
                (self.android_touch_held.skin_yaw + dt * 65.0).rem_euclid(360.0);
        }

        // Centered header title.
        let title = "Skin Customization";
        let ttw = HudBatch::text_width(&self.gui.atlas, title);
        hud.text(
            &self.gui.atlas,
            title,
            (w - ttw) * 0.5,
            12.0,
            rgba(255, 255, 255, 255),
            true,
        );

        // Left column: dark bordered 3D player preview box + Auto-rotate button.
        hud.fill(&self.gui.atlas, pr[0], pr[1], pr[2] - pr[0], pr[3] - pr[1], rgba(0x88, 0x88, 0x88, 255));
        hud.fill(
            &self.gui.atlas,
            pr[0] + 1.0,
            pr[1] + 1.0,
            (pr[2] - pr[0] - 2.0).max(0.0),
            (pr[3] - pr[1] - 2.0).max(0.0),
            rgba(0x18, 0x18, 0x18, 255),
        );
        self.android_ensure_preview_player_model();
        let size = ((pr[2] - pr[0]) * 0.68).min((pr[3] - pr[1]) * 0.43).max(16.0);
        if self.player_model.is_some() {
            self.draw_player_preview_yaw(
                hud,
                pr[0] + 2.0,
                pr[1] + 2.0,
                pr[2] - 2.0,
                pr[3] - 2.0,
                size,
                0.0625,
                self.android_touch_held.skin_yaw,
            );
        } else {
            let ax = (pr[0] + pr[2]) * 0.5;
            let ay = (pr[1] + pr[3]) * 0.5 - 32.0;
            hud.fill(&self.gui.atlas, ax - 10.0, ay, 20.0, 20.0, rgba(0xC6, 0x9C, 0x72, 255));
            hud.fill(&self.gui.atlas, ax - 10.0, ay, 20.0, 6.0, rgba(0x4A, 0x2F, 0x1B, 255));
            hud.fill(&self.gui.atlas, ax - 7.0, ay + 9.0, 3.0, 2.0, rgba(0x2A, 0x2A, 0x5A, 255));
            hud.fill(&self.gui.atlas, ax + 4.0, ay + 9.0, 3.0, 2.0, rgba(0x2A, 0x2A, 0x5A, 255));
            hud.fill(&self.gui.atlas, ax - 4.0, ay + 13.0, 8.0, 2.0, rgba(0x8A, 0x5A, 0x3C, 255));
            hud.fill(&self.gui.atlas, ax - 10.0, ay + 20.0, 20.0, 24.0, rgba(0x00, 0xA8, 0xA8, 255));
            hud.fill(&self.gui.atlas, ax - 16.0, ay + 20.0, 6.0, 20.0, rgba(0x00, 0xA8, 0xA8, 255));
            hud.fill(&self.gui.atlas, ax - 16.0, ay + 34.0, 6.0, 6.0, rgba(0xC6, 0x9C, 0x72, 255));
            hud.fill(&self.gui.atlas, ax + 10.0, ay + 20.0, 6.0, 20.0, rgba(0x00, 0xA8, 0xA8, 255));
            hud.fill(&self.gui.atlas, ax + 10.0, ay + 34.0, 6.0, 6.0, rgba(0xC6, 0x9C, 0x72, 255));
            hud.fill(&self.gui.atlas, ax - 10.0, ay + 44.0, 9.5, 18.0, rgba(0x3E, 0x4A, 0x9E, 255));
            hud.fill(&self.gui.atlas, ax + 0.5, ay + 44.0, 9.5, 18.0, rgba(0x3E, 0x4A, 0x9E, 255));
        }
        let rot_lbl = if self.android_touch_held.skin_auto_rotate {
            "Auto-rotate: ON"
        } else {
            "Auto-rotate: OFF"
        };
        Self::draw_skin_btn(
            hud,
            &self.gui.atlas,
            [left, h - 55.0, preview, 20.0],
            rot_lbl,
            rgba(255, 255, 255, 255),
            true,
        );

        // Right column: Skins | Capes tabs.
        let gap = 8.0;
        let half_w = (right_w - gap) * 0.5;
        let white = rgba(255, 255, 255, 255);
        let green = rgba(0x55, 0xFF, 0x55, 255);
        let gray = rgba(0xC0, 0xC0, 0xC0, 255);
        Self::draw_skin_btn(
            hud,
            &self.gui.atlas,
            [right_x, 33.0, half_w, 20.0],
            "Skins",
            if !self.android_touch_held.skin_tab_capes { green } else { white },
            true,
        );
        Self::draw_skin_btn(
            hud,
            &self.gui.atlas,
            [right_x + half_w + gap, 33.0, half_w, 20.0],
            "Capes",
            if self.android_touch_held.skin_tab_capes { green } else { white },
            true,
        );

        // Scrollable right area.
        let area_top = 58.0;
        let area_bot = h - 34.0;
        let area_h = (area_bot - area_top).max(20.0);
        let col_w = (right_w - 10.0 - gap) * 0.5;
        let sx = right_x;
        let scroll = self.android_touch_held.skin_scroll;
        let mut cy = area_top + 4.0 - scroll;

        let draw_row_visible = |y: f32, rh: f32| y + rh > area_top && y < area_bot;
        let panel_clip_start = hud.vertices.len();
        let max_y;

        if !self.android_touch_held.skin_tab_capes {
            let playing = format!("Playing as {}", self.options.player_name());
            let ptw = HudBatch::text_width(&self.gui.atlas, &playing);
            if draw_row_visible(cy, 12.0) {
                hud.text(&self.gui.atlas, &playing, sx + ((right_w - 10.0 - ptw) * 0.5).max(0.0), cy, gray, true);
            }
            cy += 16.0;
            // Default | Model: Classic/Slim
            let is_default = self.android_touch_held.skin_selected.is_none();
            if draw_row_visible(cy, 20.0) {
                Self::draw_skin_btn(hud, &self.gui.atlas, [sx, cy, col_w, 20.0], "Default", if is_default { green } else { white }, true);
                let model_lbl = if self.android_touch_held.skin_model_slim { "Model: Slim" } else { "Model: Classic" };
                Self::draw_skin_btn(hud, &self.gui.atlas, [sx + col_w + gap, cy, col_w, 20.0], model_lbl, white, !is_default);
            }
            cy += 24.0;
            // Import Skin... | Ely.by Skins: ON/OFF
            if draw_row_visible(cy, 20.0) {
                Self::draw_skin_btn(hud, &self.gui.atlas, [sx, cy, col_w, 20.0], "Import Skin...", white, true);
                let ely_lbl = if self.android_touch_held.skin_ely_enabled { "Ely.by Skins: ON" } else { "Ely.by Skins: OFF" };
                Self::draw_skin_btn(hud, &self.gui.atlas, [sx + col_w + gap, cy, col_w, 20.0], ely_lbl, white, true);
            }
            cy += 26.0;
            // Info lines (matching e9a1wd.jpg).
            let saved_note = self.android_touch_held.skin_saved_label.as_str();
            for line in [
                saved_note,
                "Ely.by Skins: a player without a skin shows the one",
                "their name has on ely.by (yours too, on Default)",
            ] {
                if draw_row_visible(cy, 10.0) {
                    let ltw = HudBatch::text_width(&self.gui.atlas, line);
                    hud.text(&self.gui.atlas, line, sx + ((right_w - 10.0 - ltw) * 0.5).max(0.0), cy, gray, false);
                }
                cy += 11.0;
            }
            cy += 4.0;
            if let Some(status) = self.android_touch_held.skin_status.as_deref() {
                if draw_row_visible(cy, 10.0) {
                    let stw = HudBatch::text_width(&self.gui.atlas, status);
                    hud.text(&self.gui.atlas, status, sx + ((right_w - 10.0 - stw) * 0.5).max(0.0), cy, green, false);
                }
                cy += 12.0;
            }
            // Saved PNG skins (borrowed slice avoids per-frame Vec allocation).
            for chunk in self.android_touch_held.skin_saved_files.chunks(2) {
                if draw_row_visible(cy, 20.0) {
                    for (ci, name) in chunk.iter().enumerate() {
                        let active = self.android_touch_held.skin_selected.as_deref() == Some(name.as_str());
                        let label = name.strip_suffix(".png").unwrap_or(name);
                        Self::draw_skin_btn(
                            hud,
                            &self.gui.atlas,
                            [sx + ci as f32 * (col_w + gap), cy, col_w, 20.0],
                            label,
                            if active { green } else { white },
                            true,
                        );
                    }
                }
                cy += 24.0;
            }
            // 2-column vanilla skin part toggles wired directly to self.settings.file & main_hand_left.
            let parts: [(&str, &str); 7] = [
                ("modelPart_cape", "Cape"),
                ("modelPart_jacket", "Jacket"),
                ("modelPart_left_sleeve", "Left Sleeve"),
                ("modelPart_right_sleeve", "Right Sleeve"),
                ("modelPart_left_pants_leg", "Left Pants Leg"),
                ("modelPart_right_pants_leg", "Right Pants Leg"),
                ("modelPart_hat", "Hat"),
            ];
            let mut idx = 0usize;
            while idx < parts.len() + 1 {
                if draw_row_visible(cy, 20.0) {
                    for ci in 0..2 {
                        let i = idx + ci;
                        let bx = sx + ci as f32 * (col_w + gap);
                        if i < parts.len() {
                            let (key, name) = parts[i];
                            let on = self.settings.file.bool(key);
                            let lbl = format!("{name}: {}", if on { "ON" } else { "OFF" });
                            Self::draw_skin_btn(hud, &self.gui.atlas, [bx, cy, col_w, 20.0], &lbl, white, true);
                        } else if i == parts.len() {
                            let lbl = if self.settings.main_hand_left { "Main Hand: Left" } else { "Main Hand: Right" };
                            Self::draw_skin_btn(hud, &self.gui.atlas, [bx, cy, col_w, 20.0], lbl, white, true);
                        }
                    }
                }
                cy += 24.0;
                idx += 2;
            }
            max_y = (cy + scroll) - (area_top + 4.0);
        } else {
            // Capes tab.
            let playing = format!("Capes for {}", self.options.player_name());
            let ptw = HudBatch::text_width(&self.gui.atlas, &playing);
            hud.text(&self.gui.atlas, &playing, sx + ((right_w - 10.0 - ptw) * 0.5).max(0.0), cy, gray, true);
            cy += 18.0;
            let acc_on = self.android_touch_held.skin_cape_mode == 0;
            let hid_on = self.android_touch_held.skin_cape_mode == 1;
            Self::draw_skin_btn(hud, &self.gui.atlas, [sx, cy, col_w, 20.0], "Account Cape", if acc_on { green } else { white }, true);
            Self::draw_skin_btn(hud, &self.gui.atlas, [sx + col_w + gap, cy, col_w, 20.0], "Hidden", if hid_on { green } else { white }, true);
            cy += 28.0;
            let note = "Tap a cape PNG from skins/ (64x32):";
            let ntw = HudBatch::text_width(&self.gui.atlas, note);
            hud.text(&self.gui.atlas, note, sx + ((right_w - 10.0 - ntw) * 0.5).max(0.0), cy, gray, false);
            cy += 16.0;
            for chunk in self.android_touch_held.skin_saved_files.chunks(2) {
                if draw_row_visible(cy, 20.0) {
                    for (ci, name) in chunk.iter().enumerate() {
                        let active = self.android_touch_held.skin_cape_mode == 2
                            && self.android_touch_held.skin_cape_selected.as_deref() == Some(name.as_str());
                        let label = name.strip_suffix(".png").unwrap_or(name);
                        Self::draw_skin_btn(
                            hud,
                            &self.gui.atlas,
                            [sx + ci as f32 * (col_w + gap), cy, col_w, 20.0],
                            label,
                            if active { green } else { white },
                            true,
                        );
                    }
                }
                cy += 24.0;
            }
            max_y = ((cy + scroll) - (area_top + 4.0)).max(area_h);
        }

        // Scissor-clip scrollable right panel content cleanly between area_top and area_bot.
        hud.clip_since(panel_clip_start, right_x, area_top, right_x + right_w, area_bot);

        // Scrollbar on the right edge of the scrollable panel (matching e9a1wd.jpg).
        let bar_x = right_x + right_w - 4.0;
        hud.fill(&self.gui.atlas, bar_x, area_top, 4.0, area_h, rgba(0, 0, 0, 180));
        let max_scroll = (max_y - area_h).max(0.0);
        self.android_touch_held.skin_scroll = scroll.clamp(0.0, max_scroll);
        let thumb_h = if max_scroll > 0.0 {
            (area_h * area_h / max_y).clamp(18.0, area_h)
        } else {
            area_h
        };
        let thumb_y = if max_scroll > 0.0 {
            area_top + (area_h - thumb_h) * (self.android_touch_held.skin_scroll / max_scroll)
        } else {
            area_top
        };
        hud.fill(&self.gui.atlas, bar_x, thumb_y, 4.0, thumb_h, rgba(0xE8, 0xE8, 0xE8, 255));

        // Footer bar: Open Skin Folder | Done.
        let fw = ((w - 24.0) * 0.5).clamp(100.0, 150.0);
        let fx = (w - (fw * 2.0 + 8.0)) * 0.5;
        let fy = h - 27.0;
        Self::draw_skin_btn(hud, &self.gui.atlas, [fx, fy, fw, 20.0], "Open Skin Folder", white, true);
        Self::draw_skin_btn(hud, &self.gui.atlas, [fx + fw + 8.0, fy, fw, 20.0], "Done", white, true);
    }

    /// Touch handler for the exact Starling 2-column `Skin Customization` screen (`e9a1wd.jpg`).
    fn touch_starling_skin_screen(&mut self, touch: Touch, gw: f32, gh: f32, p: [f32; 2]) -> bool {
        let (left, preview, right_x, right_w, pr) = Self::starling_skin_geo(gw, gh);
        let gap = 8.0;
        let half_w = (right_w - gap) * 0.5;
        let col_w = (right_w - 10.0 - gap) * 0.5;
        let area_top = 58.0;
        let area_bot = gh - 34.0;
        let in_r = |r: [f32; 4]| p[0] >= r[0] && p[0] <= r[0] + r[2] && p[1] >= r[1] && p[1] <= r[1] + r[3];

        // 360-degree touch drag inside the 3D character preview box.
        if touch.phase == TouchPhase::Started && p[0] >= pr[0] && p[0] <= pr[2] && p[1] >= pr[1] && p[1] <= pr[3] {
            self.android_touch_held.skin_yaw_drag = Some((touch.id, p[0]));
            return true;
        }
        if touch.phase == TouchPhase::Moved
            && let Some((id, last_x)) = self.android_touch_held.skin_yaw_drag
            && id == touch.id
        {
            let dx = p[0] - last_x;
            self.android_touch_held.skin_yaw =
                (self.android_touch_held.skin_yaw - dx * 2.4).rem_euclid(360.0);
            self.android_touch_held.skin_yaw_drag = Some((id, p[0]));
            return true;
        }
        if matches!(touch.phase, TouchPhase::Ended | TouchPhase::Cancelled)
            && self.android_touch_held.skin_yaw_drag.is_some_and(|(id, _)| id == touch.id)
        {
            self.android_touch_held.skin_yaw_drag = None;
            return true;
        }

        // Vertical scroll inside right panel.
        if touch.phase == TouchPhase::Started && p[0] >= right_x && p[0] <= right_x + right_w && p[1] >= area_top && p[1] <= area_bot {
            self.android_touch_held.skin_scroll_touch = Some((touch.id, p[1], p[1], false));
            return true;
        }
        if touch.phase == TouchPhase::Moved
            && let Some((id, start_y, last_y, mut scrolling)) = self.android_touch_held.skin_scroll_touch
            && id == touch.id
        {
            if !scrolling && (p[1] - start_y).abs() > 8.0 {
                scrolling = true;
            }
            if scrolling {
                let dy = last_y - p[1];
                self.android_touch_held.skin_scroll = (self.android_touch_held.skin_scroll + dy).max(0.0);
            }
            self.android_touch_held.skin_scroll_touch = Some((id, start_y, p[1], scrolling));
            return true;
        }
        if matches!(touch.phase, TouchPhase::Ended | TouchPhase::Cancelled)
            && let Some((id, _, _, scrolling)) = self.android_touch_held.skin_scroll_touch.take()
            && id == touch.id
            && scrolling
        {
            return true;
        }
        if touch.phase != TouchPhase::Started && touch.phase != TouchPhase::Ended {
            return true;
        }
        if touch.phase == TouchPhase::Started {
            // Immediate buttons outside the scrollable list.
            if in_r([left, gh - 55.0, preview, 20.0]) {
                self.android_touch_held.skin_auto_rotate = !self.android_touch_held.skin_auto_rotate;
                self.audio.play_button_click();
                return true;
            }
            if in_r([right_x, 33.0, half_w, 20.0]) {
                self.android_touch_held.skin_tab_capes = false;
                self.android_touch_held.skin_scroll = 0.0;
                self.audio.play_button_click();
                return true;
            }
            if in_r([right_x + half_w + gap, 33.0, half_w, 20.0]) {
                self.android_touch_held.skin_tab_capes = true;
                self.android_touch_held.skin_scroll = 0.0;
                self.audio.play_button_click();
                return true;
            }
            let fw = ((gw - 24.0) * 0.5).clamp(100.0, 150.0);
            let fx = (gw - (fw * 2.0 + 8.0)) * 0.5;
            let fy = gh - 27.0;
            if in_r([fx, fy, fw, 20.0]) {
                self.audio.play_button_click();
                self.android_touch_held.skin_saved_loaded = false;
                let _ = std::fs::create_dir_all(Self::game_dir().join("skins"));
                let _ = horizon_client_render::android_runtime::open_documents("skins");
                return true;
            }
            if in_r([fx + fw + 8.0, fy, fw, 20.0]) {
                self.audio.play_button_click();
                let _ = self.pad_back();
                return true;
            }
            return true;
        }
        // TouchPhase::Ended (non-scroll tap) inside scrollable right area.
        if !(p[0] >= right_x && p[0] <= right_x + right_w && p[1] >= area_top && p[1] <= area_bot) {
            return true;
        }
        let sx = right_x;
        let mut cy = area_top + 4.0 - self.android_touch_held.skin_scroll;
        if !self.android_touch_held.skin_tab_capes {
            cy += 16.0;
            // Default | Model
            if in_r([sx, cy, col_w, 20.0]) {
                self.android_touch_held.skin_selected = None;
                self.apply_selected_skin();
                self.save_skin_prefs();
                self.audio.play_button_click();
                return true;
            }
            if in_r([sx + col_w + gap, cy, col_w, 20.0]) && self.android_touch_held.skin_selected.is_some() {
                self.android_touch_held.skin_model_slim = !self.android_touch_held.skin_model_slim;
                self.apply_selected_skin();
                self.save_skin_prefs();
                self.audio.play_button_click();
                return true;
            }
            cy += 24.0;
            // Import Skin... | Ely.by Skins
            if in_r([sx, cy, col_w, 20.0]) {
                self.audio.play_button_click();
                self.android_touch_held.skin_saved_loaded = false;
                let dir = Self::game_dir().join("skins");
                if let Err(e) = std::fs::create_dir_all(&dir) {
                    log::warn!("Horizon Android: failed to create skins dir: {e}");
                    self.android_touch_held.skin_status = Some(format!("Skins dir error: {e}"));
                }
                let _ = horizon_client_render::android_runtime::open_documents("skins");
                return true;
            }
            if in_r([sx + col_w + gap, cy, col_w, 20.0]) {
                self.android_touch_held.skin_ely_enabled = !self.android_touch_held.skin_ely_enabled;
                if self.android_touch_held.skin_selected.is_none() {
                    self.apply_selected_skin();
                }
                self.save_skin_prefs();
                self.audio.play_button_click();
                return true;
            }
            cy += 26.0 + 33.0 + 4.0;
            if self.android_touch_held.skin_status.is_some() {
                cy += 12.0;
            }
            // Saved PNG skins (borrowed lookup avoids cloning Vec every frame)
            let mut picked_skin = None;
            for chunk in self.android_touch_held.skin_saved_files.chunks(2) {
                for (ci, name) in chunk.iter().enumerate() {
                    if in_r([sx + ci as f32 * (col_w + gap), cy, col_w, 20.0]) {
                        picked_skin = Some(name.clone());
                        break;
                    }
                }
                if picked_skin.is_some() {
                    break;
                }
                cy += 24.0;
            }
            if let Some(name) = picked_skin {
                self.android_touch_held.skin_selected = Some(name);
                self.apply_selected_skin();
                self.save_skin_prefs();
                self.audio.play_button_click();
                return true;
            }
            // 2-column modelPart_* + Main Hand toggles
            let parts = [
                "modelPart_cape",
                "modelPart_jacket",
                "modelPart_left_sleeve",
                "modelPart_right_sleeve",
                "modelPart_left_pants_leg",
                "modelPart_right_pants_leg",
                "modelPart_hat",
            ];
            let mut idx = 0usize;
            while idx < parts.len() + 1 {
                for ci in 0..2 {
                    let i = idx + ci;
                    let bx = sx + ci as f32 * (col_w + gap);
                    if in_r([bx, cy, col_w, 20.0]) {
                        if i < parts.len() {
                            let cur = self.settings.file.bool(parts[i]);
                            self.settings.file.set(
                                parts[i],
                                horizon_client::options_file::V::Bool(!cur),
                            );
                        } else if i == parts.len() {
                            self.settings.main_hand_left = !self.settings.main_hand_left;
                        }
                        self.settings.save(&Self::options_path());
                        self.apply_settings();
                        self.audio.play_button_click();
                        return true;
                    }
                }
                cy += 24.0;
                idx += 2;
            }
        } else {
            cy += 18.0;
            if in_r([sx, cy, col_w, 20.0]) {
                self.android_touch_held.skin_cape_mode = 0;
                self.android_touch_held.skin_cape_selected = None;
                self.apply_selected_cape();
                self.save_skin_prefs();
                self.audio.play_button_click();
                return true;
            }
            if in_r([sx + col_w + gap, cy, col_w, 20.0]) {
                self.android_touch_held.skin_cape_mode = 1;
                self.android_touch_held.skin_cape_selected = None;
                self.apply_selected_cape();
                self.save_skin_prefs();
                self.audio.play_button_click();
                return true;
            }
            cy += 28.0 + 16.0;
            let mut picked_cape = None;
            for chunk in self.android_touch_held.skin_saved_files.chunks(2) {
                for (ci, name) in chunk.iter().enumerate() {
                    if in_r([sx + ci as f32 * (col_w + gap), cy, col_w, 20.0]) {
                        picked_cape = Some(name.clone());
                        break;
                    }
                }
                if picked_cape.is_some() {
                    break;
                }
                cy += 24.0;
            }
            if let Some(name) = picked_cape {
                self.android_touch_held.skin_cape_mode = 2;
                self.android_touch_held.skin_cape_selected = Some(name);
                self.apply_selected_cape();
                self.save_skin_prefs();
                self.audio.play_button_click();
                return true;
            }
        }
        true
    }

    /// Exact Starling Title Screen player card geometry: `(px0, py0, px1, py1, size, bx, by, bw, bh)`.
    /// Anchors the 3D player to the right of the center menu (`left = floor(w / 2) + 100`), clamped
    /// on narrower screens so it never clips off-screen.
    fn title_card_geo(w: f32, h: f32) -> (f32, f32, f32, f32, f32, f32, f32, f32, f32) {
        let bw = 90.0f32;
        let bh = 20.0f32;
        let left = ((w * 0.5).floor() + 100.0).min((w - bw - 8.0).max(0.0));
        let mid = ((left + w) * 0.5).floor();
        let room = (w - left - 4.0).max(40.0);
        let size = (h * 0.19).min(room / 1.6).min(72.0).floor().max(32.0);
        let feet = (h * 0.74).floor();
        let head_top = (feet - size * 2.05).max(16.0);
        let half_w = (room * 0.5).max(bw * 0.5);
        let px0 = (mid - half_w).max(0.0);
        let px1 = (mid + half_w).min(w);
        let bx = (mid - bw * 0.5).clamp(2.0, (w - bw - 2.0).max(2.0));
        let by = (feet + 6.0).min((h - bh - 6.0).max(4.0));
        (px0, head_top, px1, feet, size, bx, by, bw, bh)
    }

    /// Lightweight zero-alloc identity hash of the active screen/title/editor/sub-page so taps
    /// opening a new screen or switching Options/Creative tabs never auto-pop Android's soft keyboard.
    fn android_screen_mark(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        std::mem::discriminant(&self.screen).hash(&mut hasher);
        if self.screen == Screen::Options {
            std::mem::discriminant(&self.ui.options.page()).hash(&mut hasher);
        }
        if self.screen == Screen::Creative {
            self.creative_screen.selected.hash(&mut hasher);
            self.creative_screen.tab().search.hash(&mut hasher);
        }
        self.title.is_some().hash(&mut hasher);
        if let Some(t) = self.title.as_ref() {
            std::mem::discriminant(&t.mode).hash(&mut hasher);
        }
        self.sign_edit.is_some().hash(&mut hasher);
        self.book.is_some().hash(&mut hasher);
        self.dialog_open().hash(&mut hasher);
        hasher.finish()
    }

    /// True when the clean-room universal SlotTouch engine should govern touches.
    fn slot_touch_active(&self) -> bool {
        matches!(self.screen, Screen::Inventory | Screen::Creative)
            && self.title.is_none()
            && self.android_touch_controls.editor.is_none()
            && !(self.screen == Screen::Creative
                && self.creative_split_fit(self.android_gui_batch().width)
                && !self.creative_inventory_open())
    }

    /// Returns `(center_x, center_y)` in GUI pixels for a slot in the current container/inventory.
    fn android_slot_center(&self, batch: &HudBatch, slot: usize) -> Option<[f32; 2]> {
        let (ox, oy) = self.inventory_origin(batch);
        let (sx, sy) = self.slot_position(slot);
        Some([ox + sx + 8.0, oy + sy + 8.0])
    }

    /// Hit-tests slot at `p_gui`, falling back to nearest slot center within `9.0` GUI px
    /// (tight enough not to steal nearby Anvil rename, Recipe Book, Enchanting, or Trash buttons).
    fn android_slot_near(&self, batch: &HudBatch, p_gui: [f32; 2]) -> Option<usize> {
        if let Some(s) = self.slot_at(batch, p_gui[0], p_gui[1]) {
            return Some(s);
        }
        const REACH: f32 = 9.0;
        let (ox, oy) = self.inventory_origin(batch);
        let mut best: Option<(usize, f32)> = None;
        for slot in self.slots() {
            let (sx, sy) = self.slot_position(slot);
            let dx = p_gui[0] - (ox + sx + 8.0);
            let dy = p_gui[1] - (oy + sy + 8.0);
            let d = dx.hypot(dy);
            if d <= REACH && best.is_none_or(|(_, bd)| d < bd) {
                best = Some((slot, d));
            }
        }
        best.map(|(s, _)| s)
    }

    /// Returns whether `p_gui` lies inside the 3D player preview box on Survival/Creative inventory.
    fn android_on_inventory_player(&self, batch: &HudBatch, p_gui: [f32; 2]) -> bool {
        let (ox, oy) = self.inventory_origin(batch);
        let [x0, y0, x1, y1] = if self.creative_inventory_open() {
            [73.0, 6.0, 105.0, 49.0]
        } else if self.screen == Screen::Inventory
            && self.container.is_none()
            && self.station.is_none()
            && self.craft_size != 3
            && !self.mount_active()
        {
            [26.0, 8.0, 75.0, 78.0]
        } else {
            return false;
        };
        p_gui[0] >= ox + x0 && p_gui[0] <= ox + x1 && p_gui[1] >= oy + y0 && p_gui[1] <= oy + y1
    }

    /// Output/result slots across Crafting (200), Furnace/Smoker/Blast (302), Crafter (309), and Stations (650).
    fn android_is_output_slot(&self, slot: usize) -> bool {
        slot == 200
            || slot == 650
            || (slot == 302 && matches!(self.container_kind(), Some(BlockEntity::Furnace(_))))
            || (slot == 309 && matches!(self.container_kind(), Some(BlockEntity::Crafter(_))))
    }

    fn android_slot_stack(&self, slot: usize) -> Option<horizon_client::items::ItemStack> {
        if self.creative_tab_open() && slot >= Creative::DISPLAY {
            return self
                .creative_screen
                .display_window(&self.pack.names)
                .stack(slot)
                .cloned();
        }
        self.slot_view(slot)
    }

    /// Dispatches a complete vanilla mouse click on `pos` (so multiplayer servers see standard packets).
    fn android_vanilla_click(
        &mut self,
        event_loop: &dyn event_loop::EventLoopCtl,
        pos: winit::dpi::PhysicalPosition<f64>,
        button: MouseButton,
        shift: bool,
    ) {
        let held_mod = shift.then(|| {
            horizon_client_input::modifiers::hold(
                &mut self.modifiers,
                &mut self.physical_keys,
                KeyCode::ShiftLeft,
            )
        });
        self.handle_window_event_inner(
            event_loop,
            WindowEvent::CursorMoved {
                device_id: DeviceId::dummy(),
                position: pos,
            },
        );
        self.handle_window_event_inner(
            event_loop,
            WindowEvent::MouseInput {
                device_id: DeviceId::dummy(),
                state: ElementState::Pressed,
                button,
            },
        );
        self.handle_window_event_inner(
            event_loop,
            WindowEvent::MouseInput {
                device_id: DeviceId::dummy(),
                state: ElementState::Released,
                button,
            },
        );
        if let Some(held) = held_mod {
            horizon_client_input::modifiers::restore(
                &mut self.modifiers,
                &mut self.physical_keys,
                held,
            );
        }
    }

    /// Live 450ms resting hold tick (matches Starling `slot_touch_frame()`):
    /// flips `held = true`, marks `half = true`, and pulses haptics while finger rests on a splittable slot (`count > 1`).
    fn android_slot_touch_frame(&mut self) {
        const HOLD: Duration = Duration::from_millis(450);
        // 1. Universal SlotTouch live hold.
        if self.slot_touch_active()
            && let Some((id, start, start_phys, Some(slot), outside, at, false, false)) =
                self.android_touch_held.slot_touch_down
        {
            let is_display = self.creative_tab_open() && slot >= Creative::DISPLAY;
            if !self.android_is_output_slot(slot)
                && !is_display
                && at.elapsed() >= HOLD
                && self.carried.is_none()
                && self.android_slot_stack(slot).is_some_and(|s| s.count > 1)
            {
                let now = Instant::now();
                self.android_touch_held.slot_touch_down =
                    Some((id, start, start_phys, Some(slot), outside, at, true, false));
                self.android_touch_held.slot_touch_picked = Some((slot, true, now));
                horizon_client_render::android_runtime::vibrate(
                    horizon_client_input::gamepad::Pulse {
                        strong: 0.2,
                        weak: 0.35,
                        triggers: [0.0; 2],
                        millis: 25,
                    },
                );
            }
        }
        // 2. Split Creative right-panel live hold.
        if self.screen == Screen::Creative
            && self.creative_split_fit(self.android_gui_batch().width)
            && !self.creative_inventory_open()
            && !self.android_touch_held.creative_gesture_half
            && let Some((_, _, Some(rslot), Some(_), false, true, false)) =
                self.android_touch_held.creative_gesture
            && rslot != 200
            && self.carried.is_none()
            && self
                .android_touch_held
                .creative_gesture_started
                .is_some_and(|t| t.elapsed() >= HOLD)
            && self.android_creative_right_stack(rslot).is_some_and(|s| s.count > 1)
        {
            self.android_touch_held.creative_gesture_half = true;
            self.android_touch_held.creative_selected_right = Some(rslot);
            self.android_touch_held.creative_selected_right_half = true;
            Self::android_creative_clear_selection();
            horizon_client_render::android_runtime::vibrate(
                horizon_client_input::gamepad::Pulse {
                    strong: 0.2,
                    weak: 0.35,
                    triggers: [0.0; 2],
                    millis: 25,
                },
            );
        }
    }

    /// Clean-room universal SlotTouch gesture state machine (Bedrock/Starling semantics over vanilla clicks).
    fn android_handle_slot_touch(
        &mut self,
        event_loop: &dyn event_loop::EventLoopCtl,
        batch: &HudBatch,
        touch: Touch,
        p_gui: [f32; 2],
    ) -> bool {
        const HOLD: Duration = Duration::from_millis(450);
        const DOUBLE_TAP: Duration = Duration::from_millis(350);
        const SLIDE: Duration = Duration::from_millis(150);

        let scale = batch.scale.max(0.01);
        let is_display_slot = |this: &Self, s: usize| -> bool {
            this.creative_tab_open() && s >= Creative::DISPLAY
        };
        let is_spreadable = |this: &Self, s: usize| -> bool {
            !this.android_is_output_slot(s) && !is_display_slot(this, s)
        };
        let is_spread_compatible =
            |this: &Self, s: usize, src: &horizon_client::items::ItemStack| -> bool {
                is_spreadable(this, s)
                    && this
                        .android_slot_stack(s)
                        .is_none_or(|ex| ex.same_item_same_components(src))
            };
        // 3D player preview spin inside Survival / Creative Inventory tab.
        if touch.phase == TouchPhase::Started
            && self.android_on_inventory_player(batch, p_gui)
            && self.android_touch_held.slot_touch_picked.is_none()
        {
            self.android_touch_held.slot_touch_turn = Some((touch.id, p_gui[0]));
            return true;
        }
        if touch.phase == TouchPhase::Moved
            && let Some((tid, last_x)) = self.android_touch_held.slot_touch_turn
            && tid == touch.id
        {
            let dx = p_gui[0] - last_x;
            self.android_touch_held.slot_touch_spin =
                (self.android_touch_held.slot_touch_spin - dx * 2.5).rem_euclid(360.0);
            self.android_touch_held.slot_touch_turn = Some((tid, p_gui[0]));
            return true;
        }
        if matches!(touch.phase, TouchPhase::Ended | TouchPhase::Cancelled)
            && self.android_touch_held.slot_touch_turn.is_some_and(|(tid, _)| tid == touch.id)
        {
            self.android_touch_held.slot_touch_turn = None;
            return true;
        }

        let hit_slot = self.android_slot_near(batch, p_gui);
        let prev_cursor = self.cursor.position;
        self.cursor.position = (f64::from(p_gui[0]), f64::from(p_gui[1]));
        let outside = hit_slot.is_none() && self.clicked_outside(batch);
        self.cursor.position = prev_cursor;
        let slot_phys = |this: &Self, s: usize| -> Option<winit::dpi::PhysicalPosition<f64>> {
            let c = this.android_slot_center(batch, s)?;
            Some(winit::dpi::PhysicalPosition::new(
                f64::from(c[0] * scale),
                f64::from(c[1] * scale),
            ))
        };

        match touch.phase {
            TouchPhase::Started => {
                if self.ime_allowed && !self.text_field_focused() {
                    horizon_client_render::android_runtime::ime_hide();
                    self.ime_allowed = false;
                }
                if self.android_touch_held.slot_touch_down.is_some()
                    || self.android_touch_held.slot_touch_spread.is_some()
                {
                    return false;
                }
                // Let taps on non-slot widgets (search box, tabs, recipe book, scrollbar, Anvil rename) fall through cleanly,
                // while clearing any stale selection if tapping blank interior background (B11).
                if hit_slot.is_none() && !(outside && self.android_touch_held.slot_touch_picked.is_some()) {
                    self.android_touch_held.slot_touch_picked = None;
                    return false;
                }
                if self.ime_allowed {
                    horizon_client_render::android_runtime::ime_hide();
                    self.ime_allowed = false;
                }
                self.android_touch_held.slot_touch_down = Some((
                    touch.id,
                    p_gui,
                    touch.location,
                    hit_slot,
                    outside,
                    Instant::now(),
                    false, // held half
                    false, // dragging via pointer
                ));
                true
            }
            TouchPhase::Moved => {
                // Active spread drag across valid compatible non-origin, non-output, non-display slots.
                if let Some((sid, _)) = self.android_touch_held.slot_touch_spread
                    && sid == touch.id
                {
                    let origin = self.android_touch_held.slot_touch_picked.map(|(p, _, _)| p);
                    let src_stack = origin.and_then(|o| self.android_slot_stack(o));
                    if let (Some(s), Some(ref src)) = (hit_slot, src_stack)
                        && Some(s) != origin
                        && is_spread_compatible(self, s, src)
                        && let Some((_, ref mut slots)) = self.android_touch_held.slot_touch_spread
                        && !slots.contains(&s)
                    {
                        slots.push(s);
                    }
                    self.handle_window_event_inner(
                        event_loop,
                        WindowEvent::CursorMoved {
                            device_id: DeviceId::dummy(),
                            position: touch.location,
                        },
                    );
                    return true;
                }
                let Some((id, start, start_phys, slot_opt, _out, at, held, mut dragging)) =
                    self.android_touch_held.slot_touch_down
                else {
                    return false;
                };
                if id != touch.id {
                    return false;
                }
                let dx = p_gui[0] - start[0];
                let dy = p_gui[1] - start[1];
                let dist = dx.hypot(dy);
                if dragging {
                    self.handle_window_event_inner(
                        event_loop,
                        WindowEvent::CursorMoved {
                            device_id: DeviceId::dummy(),
                            position: touch.location,
                        },
                    );
                    return true;
                }
                if dist > 6.0 {
                    if let Some((picked_slot, _half, _pat)) = self.android_touch_held.slot_touch_picked
                        && is_spreadable(self, picked_slot)
                        && let Some(src_stack) = self.android_slot_stack(picked_slot)
                    {
                        // Start spread drag excluding origin slot (`picked_slot`), output slots, display slots, and incompatible items.
                        let mut slots = Vec::new();
                        if let Some(cur) = hit_slot
                            && cur != picked_slot
                            && is_spread_compatible(self, cur, &src_stack)
                        {
                            slots.push(cur);
                        }
                        self.android_touch_held.slot_touch_down = None;
                        self.android_touch_held.slot_touch_spread = Some((id, slots));
                        return true;
                    }
                    if held
                        && let Some(src) = slot_opt
                        && is_spreadable(self, src)
                        && let Some(src_stack) = self.android_slot_stack(src)
                    {
                        // Fix B4: ensure slot_touch_picked is populated for live-hold half spread!
                        self.android_touch_held.slot_touch_picked = Some((src, true, at));
                        let mut slots = Vec::new();
                        if let Some(cur) = hit_slot
                            && cur != src
                            && is_spread_compatible(self, cur, &src_stack)
                        {
                            slots.push(cur);
                        }
                        self.android_touch_held.slot_touch_down = None;
                        self.android_touch_held.slot_touch_spread = Some((id, slots));
                        return true;
                    }
                    // Fix B3: allow dragging unselected items in ANY direction (including vertical) in Survival/Furnace/Chest!
                    // Only restrict to horizontal on scrollable non-split Creative catalog display slots.
                    let allow_drag = if let Some(s) = slot_opt {
                        self.android_slot_stack(s).is_some()
                            && (!is_display_slot(self, s) || dy.abs() <= dx.abs().max(12.0))
                    } else {
                        false
                    };
                    if allow_drag {
                        dragging = true;
                        self.android_touch_held.slot_touch_down =
                            Some((id, start, start_phys, slot_opt, false, at, held, dragging));
                        self.android_vanilla_click(event_loop, start_phys, MouseButton::Left, false);
                        self.handle_window_event_inner(
                            event_loop,
                            WindowEvent::CursorMoved {
                                device_id: DeviceId::dummy(),
                                position: touch.location,
                            },
                        );
                        return true;
                    }
                }
                true
            }
            TouchPhase::Cancelled => {
                if let Some((sid, _)) = self.android_touch_held.slot_touch_spread.take()
                    && sid == touch.id
                {
                    return true;
                }
                if let Some((id, _, start_phys, _, _, _, _, dragging)) =
                    self.android_touch_held.slot_touch_down
                    && id == touch.id
                {
                    self.android_touch_held.slot_touch_down = None;
                    if dragging && self.carried.is_some() {
                        // Rollback cleanly to origin slot on touch cancel (B2).
                        self.android_vanilla_click(event_loop, start_phys, MouseButton::Left, false);
                    }
                    self.handle_window_event_inner(
                        event_loop,
                        WindowEvent::CursorMoved {
                            device_id: DeviceId::dummy(),
                            position: winit::dpi::PhysicalPosition::new(-1000.0, -1000.0),
                        },
                    );
                    return true;
                }
                false
            }
            TouchPhase::Ended => {
                // Commit QUICK_CRAFT spread drag using vanilla mouse events (origin, outputs, display, incompatible excluded).
                if let Some((sid, slots)) = self.android_touch_held.slot_touch_spread.take()
                    && sid == touch.id
                {
                    if let Some((picked_slot, half, _)) = self.android_touch_held.slot_touch_picked.take()
                        && let Some(src_pos) = slot_phys(self, picked_slot)
                        && let Some(src_stack) = self.android_slot_stack(picked_slot)
                    {
                        let targets: Vec<usize> = slots
                            .into_iter()
                            .filter(|&s| s != picked_slot && is_spread_compatible(self, s, &src_stack))
                            .collect();
                        if !targets.is_empty() {
                            let pick_btn = if half { MouseButton::Right } else { MouseButton::Left };
                            self.android_vanilla_click(event_loop, src_pos, pick_btn, false);
                            if self.carried.is_some() {
                                if let Some(first_pos) = slot_phys(self, targets[0]) {
                                    self.handle_window_event_inner(
                                        event_loop,
                                        WindowEvent::CursorMoved {
                                            device_id: DeviceId::dummy(),
                                            position: first_pos,
                                        },
                                    );
                                    self.handle_window_event_inner(
                                        event_loop,
                                        WindowEvent::MouseInput {
                                            device_id: DeviceId::dummy(),
                                            state: ElementState::Pressed,
                                            button: MouseButton::Left,
                                        },
                                    );
                                    for &s in &targets[1..] {
                                        if let Some(sp) = slot_phys(self, s) {
                                            self.handle_window_event_inner(
                                                event_loop,
                                                WindowEvent::CursorMoved {
                                                    device_id: DeviceId::dummy(),
                                                    position: sp,
                                                },
                                            );
                                        }
                                    }
                                    self.handle_window_event_inner(
                                        event_loop,
                                        WindowEvent::MouseInput {
                                            device_id: DeviceId::dummy(),
                                            state: ElementState::Released,
                                            button: MouseButton::Left,
                                        },
                                    );
                                }
                                // Put any remainder back cleanly into origin slot.
                                if self.carried.is_some() {
                                    self.android_vanilla_click(event_loop, src_pos, MouseButton::Left, false);
                                }
                            }
                        }
                    }
                    self.handle_window_event_inner(
                        event_loop,
                        WindowEvent::CursorMoved {
                            device_id: DeviceId::dummy(),
                            position: winit::dpi::PhysicalPosition::new(-1000.0, -1000.0),
                        },
                    );
                    return true;
                }

                let Some((id, _, start_phys, down_slot, down_outside, at, held, dragging)) =
                    self.android_touch_held.slot_touch_down
                else {
                    return false;
                };
                if id != touch.id {
                    return false;
                }
                self.android_touch_held.slot_touch_down = None;
                let now = Instant::now();
                let is_hold = held || now.duration_since(at) >= HOLD;

                if dragging {
                    // Fix B2: send a complete Pressed+Released click at destination (or return to origin)
                    // so `self.carried` is NEVER left stuck invisible off-screen!
                    if self.carried.is_some() {
                        if let Some(dst_slot) = hit_slot
                            && let Some(dst_pos) = slot_phys(self, dst_slot)
                        {
                            self.android_vanilla_click(event_loop, dst_pos, MouseButton::Left, false);
                            if self.carried.is_some() {
                                self.android_vanilla_click(event_loop, start_phys, MouseButton::Left, false);
                            }
                        } else if outside {
                            self.android_vanilla_click(event_loop, touch.location, MouseButton::Left, false);
                        } else {
                            self.android_vanilla_click(event_loop, start_phys, MouseButton::Left, false);
                        }
                        self.audio.play_button_click();
                    }
                    self.handle_window_event_inner(
                        event_loop,
                        WindowEvent::CursorMoved {
                            device_id: DeviceId::dummy(),
                            position: winit::dpi::PhysicalPosition::new(-1000.0, -1000.0),
                        },
                    );
                    return true;
                }

                // Tapped outside while a stack is picked -> throw stack via vanilla clicks.
                if (down_outside || outside) && down_slot.is_none() {
                    if let Some((picked_slot, half, _)) = self.android_touch_held.slot_touch_picked.take()
                        && let Some(src_pos) = slot_phys(self, picked_slot)
                    {
                        let pick_btn = if half { MouseButton::Right } else { MouseButton::Left };
                        self.android_vanilla_click(event_loop, src_pos, pick_btn, false);
                        self.android_vanilla_click(event_loop, touch.location, MouseButton::Left, false);
                        self.audio.play_button_click();
                    }
                    return true;
                }

                let Some(slot) = down_slot.or(hit_slot) else {
                    return true;
                };

                // Helper for Shift+Click quick-move with full-container slide diff (B1, B5).
                let do_quick_move = |this: &mut Self, target_slot: usize| {
                    if let Some(pos) = slot_phys(this, target_slot) {
                        let all_slots = this.slots();
                        let before_stacks: Vec<(usize, Option<horizon_client::items::ItemStack>)> =
                            all_slots
                                .iter()
                                .copied()
                                .map(|s| (s, this.android_slot_stack(s)))
                                .collect();
                        let src_stack = this.android_slot_stack(target_slot);
                        this.android_vanilla_click(event_loop, pos, MouseButton::Left, true);
                        this.android_touch_held
                            .slot_touch_slides
                            .retain(|(_, _, _, t)| now.duration_since(*t) < SLIDE);
                        if let Some(st) = src_stack {
                            for (s, before) in before_stacks {
                                if s != target_slot {
                                    let after = this.android_slot_stack(s);
                                    if after != before
                                        && after.as_ref().is_some_and(|a| a.same_item_same_components(&st))
                                    {
                                        let moved_st = after.unwrap_or(st);
                                        this.android_touch_held
                                            .slot_touch_slides
                                            .push((moved_st, target_slot, s, now));
                                        break;
                                    }
                                }
                            }
                        }
                        this.audio.play_button_click();
                    }
                };

                // Fix B5: when in-inventory `↓` Shift button is active, 1 tap immediately quick-moves!
                if self.android_touch_controls.inventory_shift
                    && self.carried.is_none()
                    && self.android_slot_stack(slot).is_some()
                {
                    do_quick_move(self, slot);
                    self.android_touch_held.slot_touch_picked = None;
                    self.handle_window_event_inner(
                        event_loop,
                        WindowEvent::CursorMoved {
                            device_id: DeviceId::dummy(),
                            position: winit::dpi::PhysicalPosition::new(-1000.0, -1000.0),
                        },
                    );
                    return true;
                }

                if let Some((prev_slot, prev_half, prev_at)) = self.android_touch_held.slot_touch_picked {
                    if prev_slot == slot {
                        if !is_hold && now.duration_since(prev_at) < DOUBLE_TAP {
                            // Double-tap -> vanilla Shift+Click quick-move + full container snapshot diff slide!
                            do_quick_move(self, slot);
                            self.android_touch_held.slot_touch_picked = None;
                        } else if held {
                            // Hold was already flipped live by `android_slot_touch_frame`; keep selected half!
                            self.android_touch_held.slot_touch_picked = Some((slot, true, now));
                        } else if is_hold
                            && !is_display_slot(self, slot)
                            && !self.android_is_output_slot(slot)
                            && self.android_slot_stack(slot).is_some_and(|s| s.count > 1)
                        {
                            self.android_touch_held.slot_touch_picked = Some((slot, !prev_half, now));
                        } else {
                            self.android_touch_held.slot_touch_picked = None;
                        }
                    } else if let (Some(src_pos), Some(dst_pos)) = (slot_phys(self, prev_slot), slot_phys(self, slot)) {
                        // Move / merge / swap via vanilla clicks + snapshot slide!
                        let moved = self.android_slot_stack(prev_slot);
                        let before_dst = self.android_slot_stack(slot);
                        let pick_btn = if prev_half { MouseButton::Right } else { MouseButton::Left };
                        self.android_vanilla_click(event_loop, src_pos, pick_btn, false);
                        self.android_vanilla_click(event_loop, dst_pos, MouseButton::Left, false);
                        if self.carried.is_some() {
                            self.android_vanilla_click(event_loop, src_pos, MouseButton::Left, false);
                        }
                        if self.android_slot_stack(slot) != before_dst
                            && let Some(st) = moved
                        {
                            self.android_touch_held.slot_touch_slides.retain(|(_, _, _, t)| now.duration_since(*t) < SLIDE);
                            self.android_touch_held.slot_touch_slides.push((st, prev_slot, slot, now));
                        }
                        self.android_touch_held.slot_touch_picked = None;
                        self.audio.play_button_click();
                    }
                } else if self.android_slot_stack(slot).is_some() || self.carried.is_some() {
                    if self.carried.is_some() {
                        if let Some(dst_pos) = slot_phys(self, slot) {
                            self.android_vanilla_click(event_loop, dst_pos, MouseButton::Left, false);
                            self.audio.play_button_click();
                        }
                    } else {
                        // Single tap selects (NO floating item!); long hold >= 450ms selects half on splittable slots (`count > 1`).
                        let pick_half = is_hold
                            && !is_display_slot(self, slot)
                            && !self.android_is_output_slot(slot)
                            && self.android_slot_stack(slot).is_some_and(|s| s.count > 1);
                        self.android_touch_held.slot_touch_picked = Some((slot, pick_half, now));
                        self.audio.play_button_click();
                    }
                }

                // Always clear sticky white hover border after lifting finger.
                self.handle_window_event_inner(
                    event_loop,
                    WindowEvent::CursorMoved {
                        device_id: DeviceId::dummy(),
                        position: winit::dpi::PhysicalPosition::new(-1000.0, -1000.0),
                    },
                );
                true
            }
        }
    }

    /// Draws the exact Starling SlotTouch visual indicators:
    /// - Crisp white 1px border (18x18) + translucent white fill (alpha 60) on picked slot
    /// - Top green bar (14x2 dark track + 7x2 green fill) ONLY when `half == true`
    /// - Live 450ms green hold bar while finger rests on a splittable (`count > 1`) non-output slot
    /// - Spread preview with white 1px border + `(existing + share).min(max)` count
    /// - Ease-out cubic 150ms sliding stack feedback
    /// - Docked purple tooltip cleanly to the right of the actual container window (left/bottom fallback + wrap)
    fn android_draw_slot_touch_overlay(&mut self, hud: &mut HudBatch) {
        use horizon_client::hud::rgba;
        const HOLD_MS: f32 = 450.0;
        const SLIDE_MS: f32 = 150.0;

        // 1. Live hold progress bar (14x2 dark track + green fill) INSIDE top of slot ONLY when count > 1 (B1, B10).
        if let Some((_, _, _, Some(slot), _, at, false, false)) = self.android_touch_held.slot_touch_down
            && !self.android_is_output_slot(slot)
            && !(self.creative_tab_open() && slot >= Creative::DISPLAY)
            && self.android_slot_stack(slot).is_some_and(|s| s.count > 1)
            && let Some(c) = self.android_slot_center(hud, slot)
        {
            let p = (at.elapsed().as_secs_f32() * 1000.0 / HOLD_MS).clamp(0.0, 1.0);
            if p > 0.10 {
                let x = c[0] - 7.0;
                let y = c[1] - 7.0;
                hud.fill(&self.gui.atlas, x, y, 14.0, 2.0, rgba(60, 60, 60, 255));
                hud.fill(&self.gui.atlas, x, y, 14.0 * p, 2.0, rgba(85, 255, 85, 255));
            }
        }

        // 2. Picked slot frame: crisp white 1px border (18x18) + alpha 60 white fill (+ 14x2/7x2 green half bar INSIDE top when half).
        let mut picked_slot_y: Option<f32> = None;
        if let Some((slot, half, _)) = self.android_touch_held.slot_touch_picked
            && let Some(c) = self.android_slot_center(hud, slot)
        {
            let x = c[0] - 8.0;
            let y = c[1] - 8.0;
            picked_slot_y = Some(y);
            let white = rgba(255, 255, 255, 255);
            hud.fill(&self.gui.atlas, x, y, 16.0, 16.0, rgba(255, 255, 255, 60));
            hud.fill(&self.gui.atlas, x - 1.0, y - 1.0, 18.0, 1.0, white);
            hud.fill(&self.gui.atlas, x - 1.0, y + 16.0, 18.0, 1.0, white);
            hud.fill(&self.gui.atlas, x - 1.0, y, 1.0, 16.0, white);
            hud.fill(&self.gui.atlas, x + 16.0, y, 1.0, 16.0, white);
            if half {
                hud.fill(&self.gui.atlas, x + 1.0, y + 1.0, 14.0, 2.0, rgba(60, 60, 60, 255));
                hud.fill(&self.gui.atlas, x + 1.0, y + 1.0, 7.0, 2.0, rgba(85, 255, 85, 255));
            }
        }

        // 3. Active spread preview: white 1px frame + (existing + share).min(max) count on compatible slots only.
        if let Some((_, ref slots)) = self.android_touch_held.slot_touch_spread
            && let Some((picked_slot, half, _)) = self.android_touch_held.slot_touch_picked
            && !slots.is_empty()
            && let Some(src) = self.android_slot_stack(picked_slot)
        {
            let valid_slots: Vec<usize> = slots
                .iter()
                .copied()
                .filter(|&s| {
                    s != picked_slot
                        && !self.android_is_output_slot(s)
                        && !(self.creative_tab_open() && s >= Creative::DISPLAY)
                        && self
                            .android_slot_stack(s)
                            .is_none_or(|ex| ex.same_item_same_components(&src))
                })
                .collect();
            if !valid_slots.is_empty() {
                let pool = if half { src.count.div_ceil(2) } else { src.count };
                let max_stack = horizon_client::menu::item_max_stack(
                    Some(&self.loop_context),
                    self.items(),
                    &src,
                )
                .max(1);
                let share = pool / valid_slots.len() as u32;
                let white = rgba(255, 255, 255, 255);
                for s in valid_slots {
                    if let Some(c) = self.android_slot_center(hud, s) {
                        let x = c[0] - 8.0;
                        let y = c[1] - 8.0;
                        hud.fill(&self.gui.atlas, x, y, 16.0, 16.0, rgba(255, 255, 255, 60));
                        hud.fill(&self.gui.atlas, x - 1.0, y - 1.0, 18.0, 1.0, white);
                        hud.fill(&self.gui.atlas, x - 1.0, y + 16.0, 18.0, 1.0, white);
                        hud.fill(&self.gui.atlas, x - 1.0, y, 1.0, 16.0, white);
                        hud.fill(&self.gui.atlas, x + 16.0, y, 1.0, 16.0, white);
                        if share > 0 {
                            let existing = self.android_slot_stack(s).map_or(0, |ex| ex.count);
                            let mut preview = src.clone();
                            preview.count = (existing + share).min(max_stack);
                            self.draw_item(hud, &preview, x, y);
                        }
                    }
                }
            }
        }

        // 4. Ease-out cubic sliding stack feedback (150ms, covers destination slot grey matching Starling slots.rs:882-883).
        let now = Instant::now();
        self.android_touch_held
            .slot_touch_slides
            .retain(|(_, _, _, t)| now.duration_since(*t).as_secs_f32() * 1000.0 < SLIDE_MS);
        let slides: Vec<_> = self.android_touch_held.slot_touch_slides.clone();
        for (st, from, to, t) in slides {
            if let (Some(a), Some(b)) = (self.android_slot_center(hud, from), self.android_slot_center(hud, to)) {
                hud.fill(&self.gui.atlas, b[0] - 8.0, b[1] - 8.0, 16.0, 16.0, rgba(139, 139, 139, 255));
                let raw = (now.duration_since(t).as_secs_f32() * 1000.0 / SLIDE_MS).clamp(0.0, 1.0);
                let ease = 1.0 - (1.0 - raw).powi(3);
                let x = a[0] + (b[0] - a[0]) * ease - 8.0;
                let y = a[1] + (b[1] - a[1]) * ease - 8.0;
                self.draw_item(hud, &st, x, y);
            }
        }

        // 5. Docked purple tooltip cleanly outside the actual container window (fixes Villager 276px & Beacon 230px — B8).
        if let Some((slot, _, _)) = self.android_touch_held.slot_touch_picked
            && self.android_touch_held.slot_touch_spread.is_none()
            && self.carried.is_none()
            && let Some(st) = self.android_slot_stack(slot)
        {
            const GAP: f32 = 8.0;
            let name = self.stack_hover_name(&st);
            let image = self.container_image(hud);
            let (ox, oy, win_w, win_h) = if self.screen == Screen::Creative {
                let (cx, cy) = self.inventory_origin(hud);
                (cx, cy, Creative::WIDTH, Creative::HEIGHT)
            } else {
                (
                    image.left as f32,
                    image.top as f32,
                    image.width as f32,
                    image.height as f32,
                )
            };
            let right_edge = ox + win_w;
            let room_right = hud.width - right_edge - GAP - 4.0;
            let room_left = ox - GAP - 4.0;
            let max_w = room_right.max(room_left).max(60.0);
            let mut lines: Vec<String> = Vec::new();
            let mut cur = String::new();
            for word in name.split_whitespace() {
                let cand = if cur.is_empty() {
                    word.to_owned()
                } else {
                    format!("{cur} {word}")
                };
                if HudBatch::text_width(&self.gui.atlas, &cand) <= max_w || cur.is_empty() {
                    cur = cand;
                } else {
                    lines.push(std::mem::replace(&mut cur, word.to_owned()));
                }
            }
            if !cur.is_empty() {
                lines.push(cur);
            }
            let joined = lines.join("\n");
            let tw = lines
                .iter()
                .map(|l| HudBatch::text_width(&self.gui.atlas, l))
                .fold(0.0_f32, f32::max);
            let base_y = picked_slot_y.unwrap_or(oy + 56.0);
            let (tx, ty) = if tw <= room_right {
                (right_edge + GAP, base_y + 4.0)
            } else if tw <= room_left {
                (ox - GAP - tw, base_y + 4.0)
            } else {
                ((ox + (win_w - tw) * 0.5).max(4.0), oy + win_h + GAP)
            };
            // tooltip() offsets (+12, -12) from the passed point; compensate so box docks cleanly at (tx, ty).
            self.tooltip(hud, &joined, tx - 12.0, ty + 12.0);
        }
    }
}

#[cfg(target_os = "android")]
fn keycode_to_char_simple(key: KeyCode, shift: bool) -> Option<char> {
    let ch = match key {
        KeyCode::KeyA => 'a',
        KeyCode::KeyB => 'b',
        KeyCode::KeyC => 'c',
        KeyCode::KeyD => 'd',
        KeyCode::KeyE => 'e',
        KeyCode::KeyF => 'f',
        KeyCode::KeyG => 'g',
        KeyCode::KeyH => 'h',
        KeyCode::KeyI => 'i',
        KeyCode::KeyJ => 'j',
        KeyCode::KeyK => 'k',
        KeyCode::KeyL => 'l',
        KeyCode::KeyM => 'm',
        KeyCode::KeyN => 'n',
        KeyCode::KeyO => 'o',
        KeyCode::KeyP => 'p',
        KeyCode::KeyQ => 'q',
        KeyCode::KeyR => 'r',
        KeyCode::KeyS => 's',
        KeyCode::KeyT => 't',
        KeyCode::KeyU => 'u',
        KeyCode::KeyV => 'v',
        KeyCode::KeyW => 'w',
        KeyCode::KeyX => 'x',
        KeyCode::KeyY => 'y',
        KeyCode::KeyZ => 'z',
        KeyCode::Digit0 => return Some(if shift { ')' } else { '0' }),
        KeyCode::Digit1 => return Some(if shift { '!' } else { '1' }),
        KeyCode::Digit2 => return Some(if shift { '@' } else { '2' }),
        KeyCode::Digit3 => return Some(if shift { '#' } else { '3' }),
        KeyCode::Digit4 => return Some(if shift { '$' } else { '4' }),
        KeyCode::Digit5 => return Some(if shift { '%' } else { '5' }),
        KeyCode::Digit6 => return Some(if shift { '^' } else { '6' }),
        KeyCode::Digit7 => return Some(if shift { '&' } else { '7' }),
        KeyCode::Digit8 => return Some(if shift { '*' } else { '8' }),
        KeyCode::Digit9 => return Some(if shift { '(' } else { '9' }),
        KeyCode::Space => return Some(' '),
        KeyCode::Minus => return Some(if shift { '_' } else { '-' }),
        KeyCode::Equal => return Some(if shift { '+' } else { '=' }),
        KeyCode::BracketLeft => return Some(if shift { '{' } else { '[' }),
        KeyCode::BracketRight => return Some(if shift { '}' } else { ']' }),
        KeyCode::Backslash => return Some(if shift { '|' } else { '\\' }),
        KeyCode::Semicolon => return Some(if shift { ':' } else { ';' }),
        KeyCode::Quote => return Some(if shift { '"' } else { '\'' }),
        KeyCode::Comma => return Some(if shift { '<' } else { ',' }),
        KeyCode::Period => return Some(if shift { '>' } else { '.' }),
        KeyCode::Slash => return Some(if shift { '?' } else { '/' }),
        KeyCode::Backquote => return Some(if shift { '~' } else { '`' }),
        _ => return None,
    };
    Some(if shift { ch.to_ascii_uppercase() } else { ch })
}
