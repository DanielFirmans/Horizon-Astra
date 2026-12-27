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
    /// Keys currently held by the on-screen touch controls (joystick, D-pad, jump, sneak, sprint).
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
        !self.android_touch_controls.settings.crosshair()
            && !self.pad.in_use
            && !self.android_touch_ui.virtual_mouse
    }

    fn android_focused_initial_text(&mut self) -> String {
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
                self.keys.release(&canonical, Source::Keyboard);
            }
            if slot == 0 && let Some(player) = &mut self.player {
                player.shift_key_down = down;
            }
            if slot == 1 && !down && let Some(player) = &mut self.player {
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
                self.physical_keys.remove(&key);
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
            // Release latched keys while keeping `modal_hold` toggle and toggled effects (F3, F3+G) ON.
            let latched_k: Vec<KeyCode> = self.android_touch_held.latched_keys.drain().collect();
            for key in latched_k {
                self.physical_keys.remove(&key);
                let _ = self.debug_key(key, horizon_client::debug_keys::KeyAction::Release);
                self.android_set_toggle_key(key, false);
            }
            let latched_m: Vec<MouseButton> =
                self.android_touch_held.latched_mouse.drain().collect();
            for btn in latched_m {
                let _ = self.play_mouse(btn, false);
            }
            self.android_touch_ui.latched_modal_tokens.clear();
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
        // Drain queued custom / Offhand touch events.
        let custom_events = self.android_touch_controls.take_custom_events();
        for (tok, down) in custom_events {
            if tok == "action:key.swapOffhand" || tok == "key.swapOffhand" {
                if down {
                    let _ = self.key_pressed(KeyCode::KeyF, KeyCode::KeyF);
                }
            } else if down {
                self.android_send_custom_input_no_loop(&tok);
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
            {
                self.android_release_pad_inputs();
            }
            return;
        }
        let state = self.android_touch_controls.poll_state();
        let mut desired: HashSet<KeyCode> = HashSet::new();
        let [lx, ly] = state.left;
        if ly > 0.30 {
            desired.insert(KeyCode::KeyW);
        }
        if ly < -0.30 {
            desired.insert(KeyCode::KeyS);
        }
        if lx < -0.30 {
            desired.insert(KeyCode::KeyA);
        }
        if lx > 0.30 {
            desired.insert(KeyCode::KeyD);
        }
        if state.held(Button::South) {
            desired.insert(KeyCode::Space);
        }
        if state.held(Button::RightStick)
            || self.android_touch_held.modal_sneak
            || self.android_touch_held.latched_keys.contains(&KeyCode::ShiftLeft)
            || self.android_touch_held.latched_keys.contains(&KeyCode::ShiftRight)
        {
            desired.insert(KeyCode::ShiftLeft);
        }
        if state.held(Button::LeftStick)
            || self.android_touch_held.modal_sprint
            || self.android_touch_held.latched_keys.contains(&KeyCode::ControlLeft)
            || self.android_touch_held.latched_keys.contains(&KeyCode::ControlRight)
        {
            desired.insert(KeyCode::ControlLeft);
        }
        if !inv_walk && state.held(Button::North) {
            self.android_touch_controls.clear();
            let _ = self.open_inventory();
            return;
        }
        if !inv_walk && state.held(Button::Start) {
            self.android_touch_controls.clear();
            let _ = self.open_pause_screen();
            return;
        }

        let to_release: Vec<KeyCode> = self
            .android_touch_held
            .pad_keys
            .difference(&desired)
            .copied()
            .collect();
        for key in to_release {
            self.android_touch_held.pad_keys.remove(&key);
            self.android_set_toggle_key(key, false);
        }
        let to_press: Vec<KeyCode> = desired
            .difference(&self.android_touch_held.pad_keys)
            .copied()
            .collect();
        for key in to_press {
            self.android_touch_held.pad_keys.insert(key);
            self.android_set_toggle_key(key, true);
        }

        if inv_walk {
            return;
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
                .contains(&MouseButton::Right);
        if want_attack != self.android_touch_held.pad_attack {
            self.android_touch_held.pad_attack = want_attack;
            let _ = self.play_mouse(MouseButton::Left, want_attack);
        }
        if want_use != self.android_touch_held.pad_use {
            self.android_touch_held.pad_use = want_use;
            let _ = self.play_mouse(MouseButton::Right, want_use);
        }

        // Short world tap (Tap-to-Interact / D-Pad Tap modes):
        // Resolve immediately while `self.android_touch_controls.aim` points at the tapped spot.
        if let Some(held_use) = self.android_touch_controls.take_tap() {
            if self.android_touch_ui.virtual_mouse && self.screen == Screen::Playing {
                if self.remote.is_some() {
                    self.remote_start_attack();
                } else {
                    self.attack();
                }
            } else if self.entity_targeted()
                && self.using.is_none()
                && self.screen == Screen::Playing
            {
                if self.remote.is_some() {
                    self.remote_start_attack();
                } else {
                    self.attack();
                }
            } else if !held_use {
                let _ = self.play_mouse(MouseButton::Right, true);
                let _ = self.play_mouse(MouseButton::Right, false);
            }
        }
    }

    fn android_send_custom_input_no_loop(&mut self, token: &str) {
        let resolved = token
            .strip_prefix("action:")
            .map_or(token, |m| horizon_client::keybinds::KeyBinds::default_of(m));
        if let Some(btn) = horizon_client::keybinds::mouse_button(resolved) {
            let _ = self.play_mouse(btn, true);
            self.android_touch_held
                .modal_mouse
                .push((btn, Instant::now() + MODAL_HOLD_DURATION));
        } else if let Some(key) = horizon_client::keybinds::key_code(resolved) {
            let _ = self.key_pressed(key, key);
        }
    }

    fn android_current_mining_progress(&self) -> f32 {
        self.mining
            .as_ref()
            .map_or(0.0, |m| m.progress.clamp(0.0, 1.0))
    }

    /// Whether the Android overlay / HUD needs fresh frames every redraw.
    pub(super) fn android_touch_busy(&self) -> bool {
        self.android_touch_controls.editor.is_some()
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
            || self.android_touch_held.pad_attack
            || self.android_touch_held.pad_use
            || (self.screen == Screen::Chat && self.title.is_none())
            || (!self.pad_in_menu() && self.player.is_some())
    }

    /// Pumps edits from Android's soft keyboard (IME) into the focused Minecraft text field
    /// (and preset/editor label fields when the HUD Layout Editor is open).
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
            if self.android_touch_controls.editor.is_some() {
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
                if crate::touch_ui::apply_editor_button_label_output(
                    &mut self.android_touch_controls,
                    &out,
                ) || crate::touch_ui::apply_editor_or_preset_output(
                    self.android_touch_controls.editor.as_mut(),
                    self.android_touch_ui.preset_dialog.as_mut(),
                    &out,
                ) {
                    if crate::touch_ui::output_dismisses(&out) {
                        horizon_client_render::android_runtime::ime_hide();
                        self.ime_allowed = false;
                    }
                    continue;
                }
            }
            match event {
                horizon_client_render::android_runtime::ImeEvent::Backspace => {
                    let _ = self.text_entry(super::text_entry::TextEntry::Backspace);
                }
                horizon_client_render::android_runtime::ImeEvent::Enter => {
                    let _ = self.text_entry(super::text_entry::TextEntry::Enter);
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
            self.android_set_toggle_key(KeyCode::ShiftLeft, false);
        }
        if in_menu && !self.android_touch_held.was_in_menu {
            self.android_release_pad_inputs();
        }
        self.android_touch_held.was_in_menu = in_menu;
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

    /// Draws touch controls (MCPE / GoyControl), HUD Layout Editor, virtual mouse pointer,
    /// top-right Back button, Chat Helper Bar, and floating K / M / ... + Control Hub overlays.
    pub(super) fn android_draw_touch_overlay(&mut self, hud: &mut HudBatch) {
        self.android_sync_pointer();
        if self.android_touch_controls.editor.is_some() {
            let profile_name = self.android_touch_controls.settings.preset_name.clone();
            crate::touch_ui::draw_hud_editor(
                &self.android_touch_controls,
                hud,
                &self.gui.atlas,
                &profile_name,
                None,
            );
            return;
        }
        let in_menu = self.pad_in_menu();
        self.android_touch_controls
            .viewport(hud.width.max(1.0) as u32, hud.height.max(1.0) as u32);
        self.android_touch_controls.in_menu = in_menu;
        self.android_touch_controls.in_inventory =
            matches!(self.screen, Screen::Inventory | Screen::Creative);
        self.android_touch_controls.goy_rendered_by_ui = true;
        self.android_touch_controls.vertical_movement =
            self.player.as_ref().is_some_and(|p| p.flying);
        self.android_touch_controls.swimming = self.player.as_ref().is_some_and(|p| p.swimming);
        self.android_touch_controls.mounted = self.riding.is_some();
        self.android_touch_controls.sneaking = self.keys.raw(&KeyCode::ShiftLeft);
        self.android_touch_controls.break_progress = self.android_current_mining_progress();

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
        self.android_touch_ui
            .draw(hud, &self.gui.atlas, in_menu && !on_title_main);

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
        if !in_menu
            && !self.ui.hide_gui
            && !self.debug
            && self.android_touch_controls.settings.mod_smart_f3_enabled
            && let Some(p) = self.player.as_ref()
        {
            let x = 4.0;
            let y = 26.0;
            let w = 118.0;
            let h = 44.0;
            hud.fill(&self.gui.atlas, x, y, w, h, 0xB8101010);
            hud.fill(&self.gui.atlas, x, y, w, 1.0, 0xFF6E6E6E);
            hud.fill(&self.gui.atlas, x, y + h - 1.0, w, 1.0, 0xFF282828);
            hud.fill(&self.gui.atlas, x, y, 1.0, h, 0xFF6E6E6E);
            hud.fill(&self.gui.atlas, x + w - 1.0, y, 1.0, h, 0xFF282828);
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
            let l1 = format!("FPS: {:.0}  {}", self.fps, facing);
            let l2 = format!(
                "XYZ: {:.0} / {:.0} / {:.0}",
                p.position.x, p.position.y, p.position.z
            );
            let l3 = format!("Day {day}  {hour:02}:{min:02}");
            hud.text(&self.gui.atlas, &l1, x + 4.0, y + 5.0, 0xFF7BE88A, true);
            hud.text(&self.gui.atlas, &l2, x + 4.0, y + 17.0, 0xFFFFFFFF, true);
            hud.text(&self.gui.atlas, &l3, x + 4.0, y + 29.0, 0xFFD8D8D8, true);
        }

        // Built-in Android Corner Minimap (top-right).
        if !in_menu
            && !self.ui.hide_gui
            && self.android_touch_controls.settings.mod_minimap_enabled
            && let Some(p) = self.player.as_ref()
        {
            let size = self
                .android_touch_controls
                .settings
                .mod_minimap_size
                .clamp(48.0, 120.0);
            let mx = (hud.width - size - 6.0).max(4.0);
            let my = 26.0;
            hud.fill(&self.gui.atlas, mx - 2.0, my - 2.0, size + 4.0, size + 4.0, 0xDD141414);
            hud.fill(&self.gui.atlas, mx - 2.0, my - 2.0, size + 4.0, 1.0, 0xFF8B8B8B);
            hud.fill(&self.gui.atlas, mx - 2.0, my + size + 1.0, size + 4.0, 1.0, 0xFF333333);
            let grid = 14usize;
            let cell = size / grid as f32;
            let half = (grid as i32) / 2;
            let px = p.position.x.floor() as i32;
            let py = p.position.y.floor() as i32;
            let pz = p.position.z.floor() as i32;
            let props = &self.pack.assets.properties;
            use horizon_world::heightmap::HeightmapState;
            use horizon_world::worldgen::terrain::TerrainBlockStates;
            for gz in 0..grid {
                for gx in 0..grid {
                    let wx = px + (gx as i32 - half) * 2;
                    let wz = pz + (gz as i32 - half) * 2;
                    let sy = self
                        .world
                        .world_surface(wx, wz, |s| props.heightmap_state(s).is_air());
                    let top_state = self.world.block(wx, (sy - 1).max(self.world.bottom_y()), wz);
                    let hs = props.heightmap_state(top_state);
                    let delta = (sy - py).clamp(-16, 16);
                    let shade = (delta * 3) as i32;
                    let (mut r, mut g, mut b) = if hs.is_air() {
                        (38i32, 46i32, 62i32)
                    } else if sy <= 63 {
                        (44, 108, 188)
                    } else if sy >= 118 {
                        (218, 224, 232)
                    } else if sy >= 94 {
                        (134, 134, 138)
                    } else {
                        (76, 148, 68)
                    };
                    r = (r + shade).clamp(0, 255);
                    g = (g + shade).clamp(0, 255);
                    b = (b + shade).clamp(0, 255);
                    let col = 0xFF00_0000 | ((r as u32) << 16) | ((g as u32) << 8) | (b as u32);
                    hud.fill(
                        &self.gui.atlas,
                        mx + gx as f32 * cell,
                        my + gz as f32 * cell,
                        cell + 0.3,
                        cell + 0.3,
                        col,
                    );
                }
            }
            // Center player dot & North label
            let pcx = mx + size * 0.5;
            let pcy = my + size * 0.5;
            hud.fill(&self.gui.atlas, pcx - 2.0, pcy - 2.0, 4.0, 4.0, 0xFFFF3A3A);
            hud.fill(&self.gui.atlas, pcx - 1.0, pcy - 1.0, 2.0, 2.0, 0xFFFFFFFF);
            hud.text(&self.gui.atlas, "N", pcx - 2.5, my + 2.0, 0xFFFFFF55, true);
        }

        // Built-in Android Zoom toggle chip (top-right, clear of Jump/Ascend/Sneak buttons).
        if !in_menu
            && !self.ui.hide_gui
            && self.android_touch_controls.settings.mod_zoom_enabled
            && self.player.is_some()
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
            let [zx, zw, zh] = [hud.width - 48.0, 42.0, 18.0];
            let on = self.android_touch_ui.zoom_active;
            hud.fill(
                &self.gui.atlas,
                zx,
                zy,
                zw,
                zh,
                if on { 0xE02E7D32 } else { 0xB8202020 },
            );
            hud.fill(
                &self.gui.atlas,
                zx,
                zy,
                zw,
                1.0,
                if on { 0xFF7BE88A } else { 0xFF8B8B8B },
            );
            hud.fill(&self.gui.atlas, zx, zy + zh - 1.0, zw, 1.0, 0xFF1A1A1A);
            let lbl = "Zoom";
            let tw = HudBatch::text_width(&self.gui.atlas, lbl);
            hud.text(
                &self.gui.atlas,
                lbl,
                zx + ((zw - tw) * 0.5).max(2.0),
                zy + 5.0,
                0xFFFFFFFF,
                true,
            );
        }

        // Title Screen 3D Player standing directly on panorama + Customize... button (Starling-style).
        if self
            .title
            .as_ref()
            .is_some_and(|t| matches!(t.mode, horizon_client::title::Mode::Main))
            && hud.width >= 360.0
        {
            let card_w = 78.0;
            let card_h = 104.0;
            let cx = hud.width - card_w - 10.0;
            let cy = (hud.height * 0.5 - card_h * 0.5).max(24.0);
            if self.player_model.is_some() {
                self.draw_player_preview(
                    hud,
                    cx + 6.0,
                    cy + 14.0,
                    cx + card_w - 6.0,
                    cy + 74.0,
                    26.0,
                    0.0625,
                );
            } else {
                // Styled Steve avatar preview when no world session model is loaded yet.
                let ax = cx + card_w * 0.5;
                let ay = cy + 20.0;
                hud.fill(&self.gui.atlas, ax - 9.0, ay, 18.0, 18.0, 0xFFC69C72);
                hud.fill(&self.gui.atlas, ax - 9.0, ay, 18.0, 5.0, 0xFF4A2F1B);
                hud.fill(&self.gui.atlas, ax - 6.0, ay + 8.0, 3.0, 2.0, 0xFF2A2A5A);
                hud.fill(&self.gui.atlas, ax + 3.0, ay + 8.0, 3.0, 2.0, 0xFF2A2A5A);
                hud.fill(&self.gui.atlas, ax - 3.0, ay + 12.0, 6.0, 2.0, 0xFF8A5A3C);
                hud.fill(&self.gui.atlas, ax - 9.0, ay + 18.0, 18.0, 22.0, 0xFF00A8A8);
                hud.fill(&self.gui.atlas, ax - 15.0, ay + 18.0, 6.0, 18.0, 0xFF00A8A8);
                hud.fill(&self.gui.atlas, ax - 15.0, ay + 30.0, 6.0, 6.0, 0xFFC69C72);
                hud.fill(&self.gui.atlas, ax + 9.0, ay + 18.0, 6.0, 18.0, 0xFF00A8A8);
                hud.fill(&self.gui.atlas, ax + 9.0, ay + 30.0, 6.0, 6.0, 0xFFC69C72);
                hud.fill(&self.gui.atlas, ax - 9.0, ay + 40.0, 8.5, 16.0, 0xFF3E4A9E);
                hud.fill(&self.gui.atlas, ax + 0.5, ay + 40.0, 8.5, 16.0, 0xFF3E4A9E);
            }
            let uname = self.options.player_name();
            let short_u: String = uname.chars().take(12).collect();
            let utw = HudBatch::text_width(&self.gui.atlas, &short_u);
            hud.text(
                &self.gui.atlas,
                &short_u,
                cx + ((card_w - utw) * 0.5).max(3.0),
                cy + 2.0,
                0xFFFFFFFF,
                true,
            );
            let (bx, by, bw, bh) = (cx + 4.0, cy + card_h - 22.0, card_w - 8.0, 20.0);
            hud.fill(&self.gui.atlas, bx, by, bw, bh, 0xFF6F6F6F);
            hud.fill(&self.gui.atlas, bx, by, bw, 1.0, 0xFFAFAFAF);
            hud.fill(&self.gui.atlas, bx, by + bh - 1.0, bw, 1.0, 0xFF333333);
            hud.fill(&self.gui.atlas, bx, by, 1.0, bh, 0xFFAFAFAF);
            hud.fill(&self.gui.atlas, bx + bw - 1.0, by, 1.0, bh, 0xFF333333);
            hud.fill(&self.gui.atlas, bx + 1.0, by + 1.0, bw - 2.0, bh - 2.0, 0xFF727272);
            let clbl = "Customize...";
            let ctw = HudBatch::text_width(&self.gui.atlas, clbl);
            hud.text(
                &self.gui.atlas,
                clbl,
                bx + ((bw - ctw) * 0.5).max(2.0),
                by + 6.0,
                0xFFFFFFFF,
                true,
            );
        }

        self.android_touch_ui.draw_floating_menu(
            hud,
            &self.gui.atlas,
            &self.android_touch_controls.settings,
        );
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
            if let Some(_prev) = self.android_touch_held.ui_touch.take() {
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
            if self.android_touch_held.ui_touch.take().is_some() {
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

        // 3. Chat Helper Bar (↑ ↓ Tab ← → Clipboard)
        if self.screen == Screen::Chat && self.title.is_none() && touch.phase == TouchPhase::Started
        {
            for (r, _, key_opt) in chat_helper_rects(gw, gh) {
                if p_gui[0] >= r[0]
                    && p_gui[0] <= r[0] + r[2]
                    && p_gui[1] >= r[1]
                    && p_gui[1] <= r[1] + r[3]
                {
                    if let Some(key) = key_opt {
                        self.chat_key_code(key, None);
                    } else {
                        use horizon_client::clipboard::Clipboard;
                        let text = self.clipboard.get();
                        if !text.is_empty() {
                            self.chat_type(&text);
                        }
                    }
                    return true;
                }
            }
        }

        let in_menu = self.pad_in_menu();

        // Title Screen Player Card "Customize..." button -> opens Page::Skin.
        if touch.phase == TouchPhase::Started
            && self
                .title
                .as_ref()
                .is_some_and(|t| matches!(t.mode, horizon_client::title::Mode::Main))
            && gw >= 360.0
        {
            let card_w = 78.0;
            let card_h = 104.0;
            let cx = gw - card_w - 10.0;
            let cy = (gh * 0.5 - card_h * 0.5).max(24.0);
            let (bx, by, bw, bh) = (cx + 6.0, cy + card_h - 24.0, card_w - 12.0, 18.0);
            if p_gui[0] >= bx && p_gui[0] <= bx + bw && p_gui[1] >= by && p_gui[1] <= by + bh {
                self.audio.play_button_click();
                self.open_options_at(true, horizon_client_render::options_ui::Page::Skin);
                return true;
            }
        }

        // In-world Zoom utility chip toggle (top-right, clear of Jump/Ascend/Sneak).
        if !in_menu
            && !self.ui.hide_gui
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
                        self.android_touch_controls.inventory_shift =
                            !self.android_touch_controls.inventory_shift;
                        self.android_set_toggle_key(
                            KeyCode::ShiftLeft,
                            self.android_touch_controls.inventory_shift,
                        );
                    }
                    return true;
                }
            }
            if self.android_touch_controls.settings.inventory_controls
                && matches!(
                    hit_ctrl,
                    Some(Control::Move | Control::Jump | Control::Sprint)
                )
                || (self.android_touch_controls.settings.inventory_controls
                    && self.android_touch_held.ui_touch != Some(touch.id)
                    && touch.phase != TouchPhase::Started
                    && self.android_touch_controls.control_at(p_norm).is_some())
            {
                let started = touch.phase == TouchPhase::Started;
                let ended = touch.phase == TouchPhase::Ended || touch.phase == TouchPhase::Cancelled;
                let _ = self
                    .android_touch_controls
                    .update(touch.id, p_norm, started, ended);
                self.android_sync_pad_state();
                return true;
            }
        }

        // 6. In-world multi-touch controls (MCPE / GoyControl)
        if !in_menu && self.player.is_some() {
            if touch.phase == TouchPhase::Cancelled {
                self.android_release_pad_inputs();
                return true;
            }
            if touch.phase == TouchPhase::Started && !self.ui.hide_gui {
                if let Some(slot) =
                    horizon_client_render::android_touch::hotbar_slot(gw, gh, p_gui)
                {
                    self.selected = slot;
                    self.audio.play_button_click();
                    return true;
                }
            }
            let started = touch.phase == TouchPhase::Started;
            let ended = touch.phase == TouchPhase::Ended;
            self.android_touch_controls
                .viewport(gw.max(1.0) as u32, gh.max(1.0) as u32);
            self.android_touch_controls.in_menu = false;
            self.android_touch_controls.in_inventory = false;
            let look_delta = self
                .android_touch_controls
                .update(touch.id, p_norm, started, ended);
            if look_delta[0].abs() > 0.0001 || look_delta[1].abs() > 0.0001 {
                let s = &self.android_touch_controls.settings;
                let sens = s.sensitivity.clamp(0.1, 3.0) as f64;
                let sign_y = if s.invert_y { -1.0 } else { 1.0 };
                let dx = look_delta[0] as f64 * 420.0 * sens;
                let dy = look_delta[1] as f64 * 420.0 * sens * sign_y;
                self.look_turn(dx, dy);
            }
            self.android_sync_pad_state();
            return true;
        }

        // 7. Universal vertical touch scrolling + menu touch-to-pointer forwarding
        let recipe_open = self.level.recipe_book.open.iter().any(|&o| o);
        let scrollable_menu =
            self.screen != Screen::Inventory || recipe_open;
        let on_creative_scrollbar = self.screen == Screen::Creative
            && self.creative_screen.inside_scrollbar(
                p_gui[0] - (gw - 195.0) * 0.5,
                p_gui[1] - (gh - 136.0) * 0.5,
            );
        // Never turn direct drags on scrollbar thumbs or Options sliders into MouseWheel (prevents inverted scroll).
        let on_native_drag = on_creative_scrollbar
            || (self.screen == Screen::Options && self.ui.options.is_dragging_or_scrolling());
        match touch.phase {
            TouchPhase::Started => {
                if self.android_touch_held.ui_touch.is_none() {
                    self.android_touch_held.ui_touch = Some(touch.id);
                    self.android_touch_held.ui_start_x = p_gui[0];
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
                        self.android_touch_held.ui_scroll = None;
                    } else if let Some((sid, start_y, last_y, mut scrolling)) =
                        self.android_touch_held.ui_scroll
                        && sid == touch.id
                    {
                        let total_dy = p_gui[1] - start_y;
                        let total_dx = (p_gui[0] - self.android_touch_held.ui_start_x).abs();
                        // Only promote to vertical scroll when moving clearly vertically (never hijack horizontal sliders).
                        if !scrolling && total_dy.abs() > 8.0 && total_dy.abs() > total_dx * 1.25 {
                            scrolling = true;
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
                if self.android_touch_held.ui_touch == Some(touch.id) {
                    self.android_touch_held.ui_touch = None;
                    let was_scrolling = self
                        .android_touch_held
                        .ui_scroll
                        .take()
                        .is_some_and(|(_, _, _, s)| s);
                    if !was_scrolling {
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
                        if touch.phase == TouchPhase::Ended {
                            let pin_k_open = self.android_touch_ui.modal_pin
                                && matches!(
                                    self.android_touch_ui.custom_input_picker,
                                    horizon_client_render::android_touch::PickerStep::Keyboard { .. }
                                );
                            let focused = self.text_field_focused();
                            if focused && !pin_k_open {
                                let initial = self.android_focused_initial_text();
                                let is_book = matches!(
                                    self.book,
                                    Some(super::books::BookScreen::Edit { .. })
                                );
                                if is_book {
                                    horizon_client_render::android_runtime::ime_show_multiline(
                                        &initial,
                                    );
                                } else {
                                    horizon_client_render::android_runtime::ime_show(&initial);
                                }
                                self.ime_allowed = true;
                            } else if !focused && self.ime_allowed {
                                self.sync_ime();
                            }
                        }
                    }
                    // Clear sticky white hover border on normal menus after lifting finger,
                    // but keep the hover cursor inside Inventory/Creative so item tooltips remain visible.
                    if !self.android_touch_ui.virtual_mouse
                        && !matches!(self.screen, Screen::Inventory | Screen::Creative)
                    {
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
                save_now = true;
                self.android_sync_pointer();
            }
            InGameMenuAction::LoadSavedProfile(idx) => {
                let saved = horizon_client_render::android_touch::Settings::list_profiles(home);
                if let Some(name) = saved.get(idx) {
                    self.android_touch_controls.settings =
                        horizon_client_render::android_touch::Settings::load_profile(home, name);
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
                self.android_touch_controls.settings.sensitivity = v.clamp(0.1, 3.0);
                save_deferred = true;
            }
            InGameMenuAction::StepTouchSensitivity(dir) => {
                let s = &mut self.android_touch_controls.settings;
                s.sensitivity = (s.sensitivity + dir as f32 * 0.1).clamp(0.1, 3.0);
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
                self.android_touch_controls.settings.resolution_scale_percent = pct.clamp(25, 100);
                save_deferred = true;
            }
            InGameMenuAction::OpenKeyboard => {
                if !self.pad_in_menu() && self.player.is_some() {
                    self.open_chat_method("");
                }
                let initial = self
                    .focused_text_edit(None)
                    .map(|e| e.value)
                    .unwrap_or_default();
                horizon_client_render::android_runtime::ime_show(&initial);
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
        let shift = self.has_shift_down()
            || self.android_touch_held.latched_keys.contains(&KeyCode::ShiftLeft)
            || self.android_touch_held.latched_keys.contains(&KeyCode::ShiftRight);
        if self.text_field_focused() {
            match key {
                KeyCode::Backspace => {
                    let _ = self.text_entry(super::text_entry::TextEntry::Backspace);
                    return;
                }
                KeyCode::Enter | KeyCode::NumpadEnter => {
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
                    let _ = self.pad_back();
                    return;
                }
                _ => {
                    if let Some(ch) = keycode_to_char_simple(key, shift) {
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
