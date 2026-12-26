//! Disabled update checker for the personal Horizon 26.4.1 Android port.
//! Prevents HTTP/version errors from querying the upstream 26.3 GoyDevv/Horizon-Android releases.
use std::{
    path::{Path, PathBuf},
    sync::Mutex,
};

pub const CURRENT_VERSION: &str = "26.4.1";
pub const REPO: &str = "";

#[derive(Clone, Debug, PartialEq)]
pub struct ReleaseInfo {
    pub version: String,
    pub tag_name: String,
    pub title: String,
    pub changelog: String,
    pub download_url: Option<String>,
    pub asset_name: String,
    pub size_bytes: u64,
    pub expected_sha256: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum UpdateStatus {
    Idle,
    Checking,
    Available(ReleaseInfo),
    Downloading {
        progress: f32,
        downloaded: u64,
        total: u64,
    },
    Downloaded {
        path: PathBuf,
        version: String,
    },
    Error(String),
    Dismissed,
}

static STATUS: Mutex<UpdateStatus> = Mutex::new(UpdateStatus::Idle);

pub fn get_status() -> UpdateStatus {
    STATUS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

pub fn set_status(new_status: UpdateStatus) {
    *STATUS.lock().unwrap_or_else(|e| e.into_inner()) = new_status;
}

pub fn dismiss() {
    set_status(UpdateStatus::Dismissed);
}

pub fn parse_version(raw: &str) -> (u32, u32, u32, u32) {
    let trimmed = raw.trim().trim_start_matches(['v', 'V']);
    let mut parts = trimmed
        .split(['.', '-', '+'])
        .filter_map(|p| p.parse::<u32>().ok());
    (
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
    )
}

pub fn is_newer_version(remote: &str, current: &str) -> bool {
    parse_version(remote) > parse_version(current)
}

pub fn should_retry_http_status(_status: u16) -> bool {
    false
}

pub fn retry_backoff_ms(_attempt: u32) -> u64 {
    0
}

pub fn parse_retry_after_secs(_value: Option<&str>) -> Option<u64> {
    None
}

pub fn classify_github_http_error(status: u16, _retry_after: Option<&str>) -> String {
    format!("Update check disabled in custom 26.4.1 build (HTTP {status})")
}

pub fn is_valid_sha256_hex(raw: &str) -> bool {
    raw.len() == 64 && raw.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn extract_expected_sha256(_release: &serde_json::Value, _asset_name: &str) -> Option<String> {
    None
}

pub fn verify_sha256_hex(actual_hex: &str, expected_hex: Option<&str>) -> Result<(), String> {
    if let Some(expected) = expected_hex
        && !actual_hex.eq_ignore_ascii_case(expected)
    {
        return Err("SHA-256 mismatch".into());
    }
    Ok(())
}

pub fn check_for_update() -> Result<Option<ReleaseInfo>, String> {
    Ok(None)
}

pub fn check_in_background() {
    set_status(UpdateStatus::Idle);
}

pub fn download_and_install_in_background(_info: ReleaseInfo, _home: PathBuf) {
    set_status(UpdateStatus::Idle);
}

pub fn trigger_install(_apk_path: &Path) {}
