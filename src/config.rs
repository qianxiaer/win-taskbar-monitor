use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;
use windows::core::{PCWSTR, w};
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_SZ,
};

const RUN_SUBKEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const RUN_VALUE_NAME: PCWSTR = w!("WinTaskbarMonitor");

const CURRENT_CONFIG_VERSION: u32 = 1;

fn default_zero() -> u32 {
    0
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LayoutMode {
    Mini,
    Compact,
}

impl Default for LayoutMode {
    fn default() -> Self {
        Self::Mini
    }
}

fn deserialize_layout_mode<'de, D>(deserializer: D) -> Result<LayoutMode, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let raw = String::deserialize(deserializer)?;
    match raw.as_str() {
        "Mini" => Ok(LayoutMode::Mini),
        "Compact" | "Single" => Ok(LayoutMode::Compact),
        _ => Ok(LayoutMode::default()),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DockSide {
    Left,
    Right,
}

impl Default for DockSide {
    fn default() -> Self {
        Self::Left
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub refresh_ms: u64,
    #[serde(deserialize_with = "deserialize_layout_mode")]
    pub layout: LayoutMode,
    pub dock_side: DockSide,
    pub offset_x: i32,
    pub show_network: bool,
    #[serde(default = "default_true")]
    pub show_hover_flyout: bool,
    #[serde(default = "default_zero")]
    pub config_version: u32,
    pub autostart_initialized: bool,
    pub autostart_enabled: bool,
    /// 启动后后台静默检查更新（右键菜单可关）
    pub auto_check_update: bool,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            refresh_ms: 1000,
            layout: LayoutMode::Mini,
            dock_side: DockSide::Left,
            offset_x: 0,
            show_network: true,
            show_hover_flyout: true,
            config_version: CURRENT_CONFIG_VERSION,
            autostart_initialized: false,
            autostart_enabled: true,
            auto_check_update: true,
        }
    }
}

pub fn config_path() -> PathBuf {
    let base = std::env::var("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("."));
    base.join("WinTaskbarMonitor").join("config.json")
}

pub fn load_config_from_str(content: &str) -> Option<(AppConfig, bool)> {
    let mut cfg = serde_json::from_str::<AppConfig>(content).ok()?;
    let mut migrated = false;
    if cfg.config_version < CURRENT_CONFIG_VERSION {
        cfg.layout = LayoutMode::Mini;
        cfg.show_hover_flyout = true;
        cfg.config_version = CURRENT_CONFIG_VERSION;
        migrated = true;
    }
    Some((cfg, migrated))
}

pub fn load_config() -> AppConfig {
    let path = config_path();
    if let Ok(content) = fs::read_to_string(&path) {
        if let Some((cfg, migrated)) = load_config_from_str(&content) {
            if migrated {
                save_config(&cfg);
            }
            return cfg;
        }
    }
    AppConfig::default()
}

pub fn save_config(cfg: &AppConfig) {
    let path = config_path();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(cfg) {
        let _ = fs::write(path, json);
    }
}

pub fn get_autostart_enabled() -> bool {
    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, RUN_SUBKEY, 0, KEY_QUERY_VALUE, &mut hkey)
            != ERROR_SUCCESS
        {
            return false;
        }
        let mut data_len = 0u32;
        let status = RegQueryValueExW(hkey, RUN_VALUE_NAME, None, None, None, Some(&mut data_len));
        let _ = RegCloseKey(hkey);
        status == ERROR_SUCCESS && data_len > 0
    }
}

pub fn set_autostart(enable: bool) -> Result<(), String> {
    unsafe {
        let mut hkey = HKEY::default();
        let status = RegOpenKeyExW(HKEY_CURRENT_USER, RUN_SUBKEY, 0, KEY_SET_VALUE, &mut hkey);
        if status != ERROR_SUCCESS {
            return Err(format!("RegOpenKeyExW failed: {:?}", status));
        }

        let result = if enable {
            let exe = std::env::current_exe()
                .map_err(|e| format!("current_exe failed: {e}"))?;
            let quoted = format!("\"{}\"", exe.to_string_lossy());
            let mut wide: Vec<u16> = quoted.encode_utf16().collect();
            wide.push(0);
            let bytes = std::slice::from_raw_parts(
                wide.as_ptr() as *const u8,
                wide.len() * std::mem::size_of::<u16>(),
            );
            let s = RegSetValueExW(hkey, RUN_VALUE_NAME, 0, REG_SZ, Some(bytes));
            if s == ERROR_SUCCESS {
                Ok(())
            } else {
                Err(format!("RegSetValueExW failed: {:?}", s))
            }
        } else {
            let s = RegDeleteValueW(hkey, RUN_VALUE_NAME);
            if s == ERROR_SUCCESS {
                Ok(())
            } else {
                // Deleting missing value is treated as disabled
                Ok(())
            }
        };

        let _ = RegCloseKey(hkey);
        result
    }
}

pub fn ensure_autostart_on_boot(cfg: &mut AppConfig) {
    if !cfg.autostart_initialized {
        cfg.autostart_enabled = true;
        cfg.autostart_initialized = true;
        let _ = set_autostart(true);
        save_config(cfg);
    } else if cfg.autostart_enabled {
        // Keep registry path up-to-date if exe was moved
        let _ = set_autostart(true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_default_config_uses_mini_and_flyout() {
        let cfg = AppConfig::default();
        assert_eq!(cfg.layout, LayoutMode::Mini);
        assert!(cfg.show_hover_flyout);
        assert_eq!(cfg.config_version, CURRENT_CONFIG_VERSION);
    }

    #[test]
    fn test_legacy_config_migrates_once_to_mini() {
        let legacy_json = r#"{
            "refresh_ms": 2000,
            "layout": "Compact",
            "dock_side": "Right",
            "offset_x": 20,
            "show_network": true,
            "autostart_initialized": true,
            "autostart_enabled": true
        }"#;
        let (cfg, migrated) = load_config_from_str(legacy_json).expect("legacy json should parse");
        assert!(migrated);
        assert_eq!(cfg.layout, LayoutMode::Mini);
        assert!(cfg.show_hover_flyout);
        assert_eq!(cfg.config_version, CURRENT_CONFIG_VERSION);
        assert_eq!(cfg.dock_side, DockSide::Right);
        assert_eq!(cfg.refresh_ms, 2000);
        assert_eq!(cfg.offset_x, 20);
    }

    #[test]
    fn test_v1_config_preserves_user_choices() {
        let v1_json = r#"{
            "refresh_ms": 1000,
            "layout": "Compact",
            "dock_side": "Right",
            "offset_x": 0,
            "show_network": false,
            "show_hover_flyout": false,
            "config_version": 1,
            "autostart_initialized": true,
            "autostart_enabled": true,
            "auto_check_update": false
        }"#;
        let (cfg, migrated) = load_config_from_str(v1_json).expect("v1 json should parse");
        assert!(!migrated);
        assert_eq!(cfg.layout, LayoutMode::Compact);
        assert!(!cfg.show_hover_flyout);
        assert!(!cfg.show_network);
        assert_eq!(cfg.config_version, 1);
    }

    #[test]
    fn test_v1_single_layout_gracefully_falls_back_to_compact() {
        let single_json = r#"{
            "refresh_ms": 2000,
            "layout": "Single",
            "dock_side": "Right",
            "offset_x": 10,
            "show_network": true,
            "show_hover_flyout": true,
            "config_version": 1
        }"#;
        let (cfg, migrated) = load_config_from_str(single_json).expect("Single json should parse");
        assert!(!migrated);
        assert_eq!(cfg.layout, LayoutMode::Compact);
        assert_eq!(cfg.dock_side, DockSide::Right);
        assert_eq!(cfg.refresh_ms, 2000);
        assert_eq!(cfg.offset_x, 10);
    }
}
