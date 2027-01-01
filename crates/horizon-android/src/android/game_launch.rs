//! Frontend-independent game launch parameters. No launcher widgets or config reads.
use std::path::PathBuf;

#[derive(Clone)]
pub(crate) struct LaunchRequest {
    pub resources: PathBuf,
    pub game_home: PathBuf,
    pub session_file: Option<PathBuf>,
    pub offline_name: String,
    pub server: String,
    pub control_socket: Option<PathBuf>,
    pub extra_arguments: Vec<String>,
    pub open_gl: bool,
    pub gpu_batching: bool,
    pub adreno_split_solid: bool,
    pub vulkan_early_depth: bool,
    pub adreno_flat_draws: bool,
    pub bedrock_break_sync: bool,
}
impl LaunchRequest {
    pub fn arguments(&self) -> Vec<String> {
        let mut args = vec![
            "--resources".into(),
            self.resources.to_string_lossy().into_owned(),
            "--game-dir".into(),
            self.game_home.to_string_lossy().into_owned(),
        ];
        if let Some(socket) = &self.control_socket {
            args.extend([
                "--control-socket".into(),
                socket.to_string_lossy().into_owned(),
            ]);
        }
        if let Some(session) = &self.session_file {
            args.extend([
                "--session-file".into(),
                session.to_string_lossy().into_owned(),
            ]);
        } else if !self.offline_name.is_empty() {
            args.extend(["--name".into(), self.offline_name.clone()]);
        }
        if !self.server.is_empty() {
            args.extend(["--server".into(), self.server.clone()]);
        }
        args.extend(self.extra_arguments.iter().cloned());
        args
    }
}
/// Loads enabled WASM `.hmod` packages via `horizon-mod-wasm` (Pulley64 on Android)
/// when the Mods Master Switch is ON. Never aborts app startup if a mod fails or
/// `horizon-wasm-std.wasm` is absent.
#[cfg(target_os = "android")]
fn load_android_wasm_mods(request: &LaunchRequest) {
    static LOADED: std::sync::Once = std::sync::Once::new();
    let list = crate::mod_list::ModList::load(&request.game_home);
    if list.disabled.contains("horizon_android_master_switch") {
        log::info!("Horizon Android: Mods Master Switch is OFF; skipping WASM mod loading.");
        return;
    }
    LOADED.call_once(|| {
        let mods_dir = request.game_home.join(horizon_mods::mod_list::DIR);
        if horizon_mods::find(&mods_dir).is_empty() {
            return;
        }
        let args = request.arguments();
        let launch = match horizon_mods::selection::LaunchArguments::parse(
            args.into_iter(),
            &request.game_home,
            &request.game_home,
            None,
        ) {
            Ok(l) => l,
            Err(e) => {
                log::warn!("Horizon Android: WASM launch args parse skipped: {e}");
                return;
            }
        };
        let player_dir = horizon_client::logging::player_dir();
        let (mut wasm, packages) =
            horizon_mod_wasm::load_installed(&launch, &player_dir, &[], &[], &[]);
        wasm.report(&[]);
        if wasm.mods.is_empty() {
            return;
        }
        let enabled = horizon_mods::mod_list::ModList::load(&request.game_home).enabled;
        let content: Vec<_> = horizon_mods::selection::content_packages_with_snapshot(
            &request.game_home,
            &enabled,
            &launch.context.dev_mods,
            Some(&packages),
        )
        .filter(|s| !wasm.refused.iter().any(|(id, _)| id == &s.package.manifest.id))
        .collect();
        let dispatched: Vec<&str> = wasm.manifests.iter().map(|m| m.id.as_str()).collect();
        let Ok(native) = horizon_mods::runtime::Runtime::load(&request.game_home, &[]) else {
            log::warn!("Horizon Android: could not build empty native runtime for WASM inventory.");
            return;
        };
        let inventory = horizon_client::entry::package_inventory(&native, &content, &dispatched);
        if let Err(failed) = wasm.initialize(&inventory) {
            log::warn!("Horizon Android: some WASM mods failed initialize: {failed:?}");
            return;
        }
        wasm.publish();
        let mods = std::mem::take(&mut wasm.mods);
        let count = mods.len();
        mod_api::__private::install(mods.into());
        log::info!("Horizon Android: loaded {count} WASM mod(s) using Pulley64.");
    });
}

/// The native host owns the window lifecycle; a future frontend supplies this request.
#[cfg(target_os = "android")]
pub(crate) fn start(
    request: LaunchRequest,
) -> horizon_client::Result<Box<dyn winit::application::ApplicationHandler>> {
    if !request.game_home.is_absolute() || !request.resources.is_absolute() {
        return Err("Game and resource directories must be absolute".into());
    }
    let previous = std::env::current_dir()?;
    std::env::set_current_dir(&request.game_home)?;
    if request.open_gl {
        horizon_client::android_runtime::configure_graphics(true);
    } else {
        horizon_client::android_runtime::configure_graphics(false);
        horizon_client::android_runtime::set_prefer_vulkan(true);
    }
    horizon_client::android_runtime::configure_gpu(request.gpu_batching);
    horizon_client::android_runtime::configure_gpu_experiments(
        request.adreno_split_solid,
        request.vulkan_early_depth,
        request.adreno_flat_draws,
    );
    horizon_client::android_runtime::configure_bedrock_break_sync(request.bedrock_break_sync);
    load_android_wasm_mods(&request);
    
    let result = horizon_client::game::android_game(request.arguments());
    if result.is_err() {
        let _ = std::env::set_current_dir(previous);
    }
    result
}
#[cfg(test)]
mod tests {
    use super::*;
    fn request() -> LaunchRequest {
        LaunchRequest {
            resources: "resources with spaces".into(),
            game_home: "profile".into(),
            session_file: None,
            offline_name: "Offline".into(),
            server: "example.test".into(),
            control_socket: None,
            extra_arguments: vec![],
            open_gl: false,
            gpu_batching: false,
            adreno_split_solid: true,
            vulkan_early_depth: false,
            adreno_flat_draws: false,
            bedrock_break_sync: false,
        }
    }
    #[test]
    fn session_identity_wins_over_offline_name() {
        let mut r = request();
        r.session_file = Some("private/session.json".into());
        let args = r.arguments();
        assert!(!args.iter().any(|a| a == "--name"));
        assert!(
            args.windows(2)
                .any(|a| a == ["--session-file", "private/session.json"])
        );
    }
    #[test]
    fn paths_are_arguments_not_shell_text_and_snapshot_is_independent() {
        let mut r = request();
        let snapshot = r.arguments();
        r.offline_name = "Changed".into();
        assert_eq!(snapshot[1], "resources with spaces");
        assert!(snapshot.windows(2).any(|a| a == ["--name", "Offline"]));
        assert!(snapshot.windows(2).any(|a| a == ["--game-dir", "profile"]));
        assert!(
            snapshot
                .windows(2)
                .any(|a| a == ["--server", "example.test"])
        );
    }
}
