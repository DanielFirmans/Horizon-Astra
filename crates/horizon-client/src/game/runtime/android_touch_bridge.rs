//! Android launcher entry point and TouchUi bridge for Horizon 26.4.1.
//! Wires the draggable K / M / ... stone-bevel buttons, Appearance-themed Keyboard (104-key)
//! and Mouse & Actions modals, dual opacity sliders, Manual/Auto-close toggle, and
//! Control Hub Launcher button (with confirmation dialog) onto Game's unified HUD & input paths.
use super::*;
use crate::touch_ui::InGameMenuAction;
use winit::event::{DeviceId, ElementState, MouseButton, MouseScrollDelta, Touch, TouchPhase};

pub use resource_tables::UiResources;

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

impl Game<'_> {
    /// Whether the Android floating overlay needs fresh HUD frames every redraw (modal open,
    /// drag active, or animation running).
    #[cfg(target_os = "android")]
    pub(super) fn android_touch_busy(&self) -> bool {
        self.android_touch_ui.floating_menu
            || self.android_touch_ui.confirm_launcher_open
            || self.android_touch_ui.custom_input_picker
                != horizon_client_render::android_touch::PickerStep::None
            || self.android_touch_ui.floating_drag.is_some()
            || self.android_touch_ui.floating_k_drag.is_some()
            || self.android_touch_ui.floating_m_drag.is_some()
            || self.android_touch_ui.custom_kb_drag.is_some()
            || self.android_touch_ui.active_modal_token().is_some()
    }

    /// Pumps edits from Android's soft keyboard (IME) into the focused Minecraft text field
    /// using `Game::text_entry`, which covers Title, Create World, Add Server, Chat, Sign, Book,
    /// Search, Anvil, and Dialog inputs uniformly.
    #[cfg(target_os = "android")]
    pub(super) fn android_poll_ime(&mut self) {
        for event in horizon_client_render::android_runtime::ime_poll() {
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

    /// Draws the floating K, M, ... buttons, Horizon Control Hub, Keyboard/Mouse modals,
    /// and Return-to-Launcher confirmation dialog on top of both Main Menu and In-Game.
    #[cfg(target_os = "android")]
    pub(super) fn android_draw_touch_overlay(&self, hud: &mut HudBatch) {
        self.android_touch_ui.draw_floating_menu(
            hud,
            &self.gui.atlas,
            &self.android_touch_controls.settings,
        );
    }

    /// Routes touch events on Android to the floating K/M/... buttons & Control Hub first.
    /// Touches outside the overlay are forwarded as left-mouse pointer events so Minecraft
    /// menus, buttons, sliders, and inventory UI respond to touch.
    #[cfg(target_os = "android")]
    pub(super) fn android_handle_touch(
        &mut self,
        event_loop: &dyn event_loop::EventLoopCtl,
        touch: Touch,
    ) -> bool {
        use std::sync::atomic::{AtomicU64, Ordering};
        const NO_TOUCH: u64 = u64::MAX;
        static ACTIVE_UI_TOUCH: AtomicU64 = AtomicU64::new(NO_TOUCH);

        let size = self
            .renderer
            .as_ref()
            .filter(|r| r.config.width > 0 && r.config.height > 0)
            .map(|r| [r.config.width, r.config.height])
            .or_else(|| {
                self.window.as_ref().map(|w| {
                    let s = w.inner_size();
                    [s.width.max(1), s.height.max(1)]
                })
            })
            .unwrap_or([1280, 720]);
        let mut scratch = HudBatch::new(size, self.settings.gui_scale_inputs());
        let p_gui = [
            touch.location.x as f32 / scratch.scale.max(0.01),
            touch.location.y as f32 / scratch.scale.max(0.01),
        ];
        if let Some(action) = self.android_touch_ui.floating_menu_touch(
            &mut scratch,
            &self.gui.atlas,
            touch.id,
            touch.phase,
            p_gui,
            &mut self.android_touch_controls.settings,
        ) {
            // If an overlay grabbed input while a Minecraft UI touch was held, release it cleanly.
            if ACTIVE_UI_TOUCH.swap(NO_TOUCH, Ordering::AcqRel) != NO_TOUCH {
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
        if self.android_touch_busy() {
            if ACTIVE_UI_TOUCH.swap(NO_TOUCH, Ordering::AcqRel) != NO_TOUCH {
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
        match touch.phase {
            TouchPhase::Started => {
                if ACTIVE_UI_TOUCH
                    .compare_exchange(NO_TOUCH, touch.id, Ordering::AcqRel, Ordering::Acquire)
                    .is_ok()
                {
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
                if ACTIVE_UI_TOUCH.load(Ordering::Acquire) == touch.id {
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
                if ACTIVE_UI_TOUCH
                    .compare_exchange(touch.id, NO_TOUCH, Ordering::AcqRel, Ordering::Acquire)
                    .is_ok()
                {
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
                    // Sync Android soft keyboard right after tapping a Minecraft text box
                    // (also re-opens it if the user had manually dismissed it).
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

    #[cfg(target_os = "android")]
    fn android_apply_menu_action(
        &mut self,
        event_loop: &dyn event_loop::EventLoopCtl,
        action: InGameMenuAction,
    ) {
        let s = &mut self.android_touch_controls.settings;
        let mut save = false;
        match action {
            InGameMenuAction::Close => {}
            InGameMenuAction::ReturnToLauncher => {
                horizon_client_render::android_runtime::return_to_launcher();
            }
            InGameMenuAction::ForceKill => {
                std::process::exit(0);
            }
            InGameMenuAction::SetModalOpacity(val) => {
                s.modal_opacity = val.clamp(0.2, 1.0);
                save = true;
            }
            InGameMenuAction::SetFloatingButtonsOpacity(val) => {
                s.floating_buttons_opacity = val.clamp(0.2, 1.0);
                save = true;
            }
            InGameMenuAction::SetModalAutoClose(auto_close) => {
                s.modal_auto_close = auto_close;
                save = true;
            }
            InGameMenuAction::SetControlStyle(style) => {
                s.control_style = style;
                save = true;
            }
            InGameMenuAction::ToggleSplitTouch => {
                s.split_controls = !s.split_controls;
                save = true;
            }
            InGameMenuAction::ToggleInvertY => {
                s.invert_y = !s.invert_y;
                save = true;
            }
            InGameMenuAction::ToggleLeftHanded => {
                s.left_handed = !s.left_handed;
                save = true;
            }
            InGameMenuAction::ToggleGyro => {
                s.gyroscope = !s.gyroscope;
                save = true;
            }
            InGameMenuAction::ToggleVirtualMouse => {
                s.virtual_mouse_enabled = !s.virtual_mouse_enabled;
                self.android_touch_ui.pointer_off = !s.virtual_mouse_enabled;
                save = true;
            }
            InGameMenuAction::ToggleSprintMode => {
                s.sprint_toggle = !s.sprint_toggle;
                save = true;
            }
            InGameMenuAction::ToggleInventoryControls => {
                s.inventory_controls = !s.inventory_controls;
                save = true;
            }
            InGameMenuAction::ToggleVibrate => {
                s.vibrate = !s.vibrate;
                save = true;
            }
            InGameMenuAction::ToggleAutoJump => {
                s.auto_jump = !s.auto_jump;
                save = true;
            }
            InGameMenuAction::ToggleGameAnimations => {
                s.disable_game_animations = !s.disable_game_animations;
                save = true;
            }
            InGameMenuAction::SetTouchSensitivity(v) => {
                s.sensitivity = v.clamp(0.1, 3.0);
                save = true;
            }
            InGameMenuAction::StepTouchSensitivity(dir) => {
                s.sensitivity = (s.sensitivity + dir as f32 * 0.1).clamp(0.1, 3.0);
                save = true;
            }
            InGameMenuAction::SetVirtualMouseSpeed(v) => {
                s.virtual_mouse_sensitivity = v.clamp(0.25, 3.0);
                save = true;
            }
            InGameMenuAction::StepVirtualMouseSpeed(dir) => {
                s.virtual_mouse_sensitivity =
                    (s.virtual_mouse_sensitivity + dir as f32 * 0.1).clamp(0.25, 3.0);
                save = true;
            }
            InGameMenuAction::SetVirtualMousePointerSize(v) => {
                s.virtual_mouse_pointer_scale = v.clamp(0.5, 2.5);
                save = true;
            }
            InGameMenuAction::SetGyroSensitivity(v) => {
                s.gyro_sensitivity = v.clamp(0.1, 3.0);
                save = true;
            }
            InGameMenuAction::StepGyroSensitivity(dir) => {
                s.gyro_sensitivity = (s.gyro_sensitivity + dir as f32 * 0.1).clamp(0.1, 3.0);
                save = true;
            }
            InGameMenuAction::SetButtonScale(v) => {
                s.button_scale = v.clamp(0.5, 2.0);
                save = true;
            }
            InGameMenuAction::StepButtonScale(dir) => {
                s.button_scale = (s.button_scale + dir as f32 * 0.05).clamp(0.5, 2.0);
                save = true;
            }
            InGameMenuAction::SetResolutionScale(pct) => {
                s.resolution_scale_percent = pct.clamp(25, 100);
                save = true;
            }
            InGameMenuAction::OpenKeyboard => {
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
            _ => {}
        }
        if save {
            let _ = self.android_touch_controls.settings.save();
        }
    }

    #[cfg(target_os = "android")]
    fn android_send_custom_input(
        &mut self,
        event_loop: &dyn event_loop::EventLoopCtl,
        token: &str,
    ) {
        if token == "mouse.scroll.up" || token == "key.mouse.scroll_up" {
            self.handle_window_event_inner(
                event_loop,
                WindowEvent::MouseWheel {
                    device_id: DeviceId::dummy(),
                    delta: MouseScrollDelta::LineDelta(0.0, 1.0),
                    phase: TouchPhase::Moved,
                },
            );
            return;
        }
        if token == "mouse.scroll.down" || token == "key.mouse.scroll_down" {
            self.handle_window_event_inner(
                event_loop,
                WindowEvent::MouseWheel {
                    device_id: DeviceId::dummy(),
                    delta: MouseScrollDelta::LineDelta(0.0, -1.0),
                    phase: TouchPhase::Moved,
                },
            );
            return;
        }
        let resolved = if let Some(mapping) = token.strip_prefix("action:") {
            horizon_client::keybinds::KeyBinds::default_of(mapping)
        } else {
            token
        };
        if let Some(button) = horizon_client::keybinds::mouse_button(resolved) {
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
            return;
        }
        if let Some(key) = horizon_client::keybinds::key_code(resolved) {
            self.android_tap_key(event_loop, key);
        }
    }

    #[cfg(target_os = "android")]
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
                _ => {}
            }
        }
        if self.title_input_active() {
            let size = self
                .renderer
                .as_ref()
                .filter(|r| r.config.width > 0 && r.config.height > 0)
                .map(|r| [r.config.width, r.config.height])
                .unwrap_or([1280, 720]);
            let batch = HudBatch::new(size, self.settings.gui_scale_inputs());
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
        self.physical_keys.insert(key);
        let _ = self.key_pressed(key, key);
        self.physical_keys.remove(&key);
    }
}
