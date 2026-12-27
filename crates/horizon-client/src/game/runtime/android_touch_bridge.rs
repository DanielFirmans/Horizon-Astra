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
    /// Keys currently held by the on-screen touch controls (joystick, D-pad, jump, sneak, sprint).
    pad_keys: HashSet<KeyCode>,
    /// Whether the on-screen touch Attack / Use buttons are currently held.
    pad_attack: bool,
    pad_use: bool,
    /// Holdable keys tapped from the K/M modal, with release deadline.
    modal_keys: Vec<(KeyCode, Instant)>,
    /// Mouse buttons tapped from the K/M modal in-world, with release deadline.
    modal_mouse: Vec<(MouseButton, Instant)>,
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
    let widths = [24.0, 24.0, 32.0, 24.0, 24.0, 42.0];
    let total_w: f32 = widths.iter().sum::<f32>() + gap * (widths.len() - 1) as f32;
    let mut x = (w - total_w - 6.0).max(4.0);
    // Keep clearly above the bottom chat input box (y = h - 14..h - 2).
    let y = (h - 42.0).max(4.0);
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

#[cfg(target_os = "android")]
impl Game<'_> {
    fn android_surface_size(&self) -> [u32; 2] {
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
            let _ = self.mapped_key(key, false, false, key, Source::Pad);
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
        let now = Instant::now();
        let modal_keys = std::mem::take(&mut self.android_touch_held.modal_keys);
        let mut keep_keys = Vec::new();
        for (key, until) in modal_keys {
            if !force_all && now < until {
                keep_keys.push((key, until));
            } else {
                self.physical_keys.remove(&key);
                let _ = self.mapped_key(key, false, false, key, Source::Pad);
            }
        }
        self.android_touch_held.modal_keys = keep_keys;

        let modal_mouse = std::mem::take(&mut self.android_touch_held.modal_mouse);
        let mut keep_mouse = Vec::new();
        for (btn, until) in modal_mouse {
            if !force_all && now < until {
                keep_mouse.push((btn, until));
            } else {
                let _ = self.play_mouse(btn, false);
            }
        }
        self.android_touch_held.modal_mouse = keep_mouse;

        if force_all {
            if self.android_touch_held.modal_sneak {
                self.android_touch_held.modal_sneak = false;
                let _ = self.mapped_key(
                    KeyCode::ShiftLeft,
                    false,
                    false,
                    KeyCode::ShiftLeft,
                    Source::Pad,
                );
            }
            if self.android_touch_held.modal_sprint {
                self.android_touch_held.modal_sprint = false;
                let _ = self.mapped_key(
                    KeyCode::ControlLeft,
                    false,
                    false,
                    KeyCode::ControlLeft,
                    Source::Pad,
                );
                if let Some(player) = &mut self.player {
                    player.sprinting = false;
                }
            }
        }
    }

    fn android_sync_pad_state(&mut self) {
        use horizon_client_input::gamepad::Button;
        if self.pad_in_menu() || self.player.is_none() || self.android_touch_controls.editor.is_some()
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
        if state.held(Button::RightStick) || self.android_touch_held.modal_sneak {
            desired.insert(KeyCode::ShiftLeft);
        }
        if state.held(Button::LeftStick) || self.android_touch_held.modal_sprint {
            desired.insert(KeyCode::ControlLeft);
        }
        if state.held(Button::North) {
            self.android_touch_controls.clear();
            let _ = self.open_inventory();
            return;
        }
        if state.held(Button::Start) {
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
            let _ = self.mapped_key(key, false, false, key, Source::Pad);
        }
        let to_press: Vec<KeyCode> = desired
            .difference(&self.android_touch_held.pad_keys)
            .copied()
            .collect();
        for key in to_press {
            self.android_touch_held.pad_keys.insert(key);
            let _ = self.mapped_key(key, true, false, key, Source::Pad);
        }

        let want_attack = state.triggers[1] > 0.5;
        let want_use = state.triggers[0] > 0.5;
        if want_attack != self.android_touch_held.pad_attack {
            self.android_touch_held.pad_attack = want_attack;
            let _ = self.play_mouse(MouseButton::Left, want_attack);
        }
        if want_use != self.android_touch_held.pad_use {
            self.android_touch_held.pad_use = want_use;
            let _ = self.play_mouse(MouseButton::Right, want_use);
        }

        // Short world tap (Tap-to-Interact / D-Pad Tap modes).
        if let Some(use_item) = self.android_touch_controls.take_tap() {
            let btn = if use_item {
                MouseButton::Right
            } else {
                MouseButton::Left
            };
            let _ = self.play_mouse(btn, true);
            self.android_touch_held
                .modal_mouse
                .push((btn, Instant::now() + Duration::from_millis(90)));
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
        if in_menu && !self.android_touch_held.was_in_menu {
            self.android_release_pad_inputs();
        }
        self.android_touch_held.was_in_menu = in_menu;
        self.android_release_modal_holds(false);
        self.android_sync_pad_state();
        if self.android_touch_held.dirty_save
            && !self.android_touch_ui.modal_opacity_dragging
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
        self.android_touch_ui.draw(hud, &self.gui.atlas, in_menu);

        // Chat Helper Bar (bottom-right: ↑ ↓ Tab ← → Paste)
        if self.screen == Screen::Chat && self.title.is_none() {
            let theme = crate::android_ui_theme::active_theme();
            let rects = chat_helper_rects(hud.width, hud.height);
            let mut ui = crate::android_ui_theme::Ui::new(&self.gui.atlas, hud, (0.0, 0.0));
            let s = ui.batch.scale / ui.density;
            for (r, label, _) in rects {
                let [rx, ry, rw, rh] = [r[0] * s, r[1] * s, r[2] * s, r[3] * s];
                ui.rounded(
                    rx,
                    ry,
                    rw,
                    rh,
                    5.0,
                    crate::android_ui_theme::color::with_alpha(theme.bg_solid, 0.88),
                );
                ui.border(
                    rx,
                    ry,
                    rw,
                    rh,
                    5.0,
                    crate::android_ui_theme::color::with_alpha(theme.accent, 0.85),
                );
                ui.centered_fit(
                    crate::android_ui_theme::Face::SemiBold,
                    9.5,
                    [rx, ry, rw, rh],
                    theme.text_primary,
                    label,
                );
            }
        }

        self.android_touch_ui.draw_floating_menu(
            hud,
            &self.gui.atlas,
            &self.android_touch_controls.settings,
        );
    }

    /// Routes touch events on Android to:
    /// 1. HUD Layout Editor (when open)
    /// 2. Floating K / M / ... buttons, Control Hub, K/M modals & Return-to-Launcher dialog
    /// 3. Chat Helper Bar (↑ ↓ Tab ← → Paste)
    /// 4. Top-right Back button (in menus)
    /// 5. Menu mouse forwarding (when in menus) OR full multi-touch in-game controls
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
            self.android_apply_menu_action(event_loop, action);
            return true;
        }
        if self.android_touch_ui.floating_menu
            || self.android_touch_ui.confirm_launcher_open
            || self.android_touch_ui.presets_modal_open
            || self.android_touch_ui.custom_input_picker
                != horizon_client_render::android_touch::PickerStep::None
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

        // 3. Chat Helper Bar (↑ ↓ Tab ← → Paste)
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

        // 4. Top-right Back button in menus
        if in_menu && touch.phase == TouchPhase::Started {
            if matches!(
                self.android_touch_ui.action(gw, gh, p_gui, true),
                Some(crate::touch_ui::Action::Key(KeyCode::Escape))
            ) {
                let _ = self.pad_back();
                return true;
            }
        }

        // 5. In-world multi-touch controls (MCPE / GoyControl)
        if !in_menu && self.player.is_some() {
            if touch.phase == TouchPhase::Cancelled {
                self.android_release_pad_inputs();
                return true;
            }
            if touch.phase == TouchPhase::Started {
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

        // 6. Menu touch-to-pointer forwarding (Title, Options, Realms, Single Biome, Inventory, Chat)
        match touch.phase {
            TouchPhase::Started => {
                if self.android_touch_held.ui_touch.is_none() {
                    self.android_touch_held.ui_touch = Some(touch.id);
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
                }
                true
            }
            TouchPhase::Moved => {
                if self.android_touch_held.ui_touch == Some(touch.id) {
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
                        let focused = self.text_field_focused();
                        if focused {
                            let initial = self
                                .focused_text_edit(None)
                                .map(|e| e.value)
                                .unwrap_or_default();
                            horizon_client_render::android_runtime::ime_show(&initial);
                            self.ime_allowed = true;
                        } else if self.ime_allowed {
                            self.sync_ime();
                        }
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
                self.chat_line(horizon_client::text::Text::literal(
                    "Logs are stored in the Horizon game folder's logs/ directory.",
                ));
            }
            InGameMenuAction::SetModalOpacity(val) => {
                self.android_touch_controls.settings.modal_opacity = val.clamp(0.2, 1.0);
                save_deferred = true;
            }
            InGameMenuAction::SetFloatingButtonsOpacity(val) => {
                self.android_touch_controls
                    .settings
                    .floating_buttons_opacity = val.clamp(0.2, 1.0);
                save_deferred = true;
            }
            InGameMenuAction::SetModalAutoClose(auto_close) => {
                self.android_touch_controls.settings.modal_auto_close = auto_close;
                save_now = true;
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
                s.sprint_toggle = !s.sprint_toggle;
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
                save_now = true;
            }
            InGameMenuAction::ToggleGameAnimations => {
                let s = &mut self.android_touch_controls.settings;
                s.disable_game_animations = !s.disable_game_animations;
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
                let _ = self.mapped_key(
                    KeyCode::ShiftLeft,
                    down,
                    false,
                    KeyCode::ShiftLeft,
                    Source::Pad,
                );
                return;
            }
            if mapping == "key.sprint" {
                self.android_touch_held.modal_sprint = !self.android_touch_held.modal_sprint;
                let down = self.android_touch_held.modal_sprint;
                let _ = self.mapped_key(
                    KeyCode::ControlLeft,
                    down,
                    false,
                    KeyCode::ControlLeft,
                    Source::Pad,
                );
                if !down && let Some(player) = &mut self.player {
                    player.sprinting = false;
                }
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

    fn android_tap_key(
        &mut self,
        event_loop: &dyn event_loop::EventLoopCtl,
        key: KeyCode,
    ) {
        let shift = self.has_shift_down();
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
                    if self.screen == Screen::Chat && self.title.is_none() =>
                {
                    self.chat_key_code(key, None);
                    return;
                }
                _ => {}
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
                let _ = self.mapped_key(
                    KeyCode::ShiftLeft,
                    down,
                    false,
                    KeyCode::ShiftLeft,
                    Source::Pad,
                );
                return;
            }
            if matches!(key, KeyCode::ControlLeft | KeyCode::ControlRight) {
                self.android_touch_held.modal_sprint = !self.android_touch_held.modal_sprint;
                let down = self.android_touch_held.modal_sprint;
                let _ = self.mapped_key(
                    KeyCode::ControlLeft,
                    down,
                    false,
                    KeyCode::ControlLeft,
                    Source::Pad,
                );
                if !down && let Some(player) = &mut self.player {
                    player.sprinting = false;
                }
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
        self.physical_keys.insert(key);
        let _ = self.key_pressed(key, key);
        self.physical_keys.remove(&key);
        // Auto-open Android soft keyboard when Chat is opened from the K/M modal.
        if self.screen == Screen::Chat && self.title.is_none() {
            let initial = self
                .focused_text_edit(None)
                .map(|e| e.value)
                .unwrap_or_default();
            horizon_client_render::android_runtime::ime_show(&initial);
            self.ime_allowed = true;
        }
    }
}
