//! Platform-appropriate user preferences persistence (NFR-06.4).
//!
//! Uses OS-standard config locations without external dependencies:
//! - Windows: `%APPDATA%\RavPDF\preferences.json`
//! - macOS: `~/Library/Application Support/RavPDF/preferences.json`
//! - Linux / Unix: `$XDG_CONFIG_HOME/ravpdf/preferences.json` or `~/.config/ravpdf/preferences.json`

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Persistent desktop viewer preferences (NFR-06.4).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppPreferences {
    pub theme_dark: bool,
    pub default_zoom: f32,
    pub js_enabled: bool,
    pub recent_files: Vec<PathBuf>,
}

impl Default for AppPreferences {
    fn default() -> Self {
        Self {
            theme_dark: true,
            default_zoom: 1.0,
            js_enabled: true,
            recent_files: Vec::new(),
        }
    }
}

/// Resolves the platform-appropriate configuration file path for RavPDF (NFR-06.4).
pub fn config_file_path() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        std::env::var_os("APPDATA")
            .map(|p| PathBuf::from(p).join("RavPDF").join("preferences.json"))
    }
    #[cfg(target_os = "macos")]
    {
        std::env::var_os("HOME").map(|p| {
            PathBuf::from(p)
                .join("Library")
                .join("Application Support")
                .join("RavPDF")
                .join("preferences.json")
        })
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
            .map(|base| base.join("ravpdf").join("preferences.json"))
    }
}

impl AppPreferences {
    pub fn load_from_path(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save_to_path(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        let tmp_path = path.with_extension(format!("json.tmp.{}", std::process::id()));
        if let Err(err) = std::fs::write(&tmp_path, json) {
            let _ = std::fs::remove_file(&tmp_path);
            return Err(err);
        }
        if let Err(err) = std::fs::rename(&tmp_path, path) {
            let _ = std::fs::remove_file(&tmp_path);
            return Err(err);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_preferences_roundtrip_and_config_path() {
        let tmp =
            std::env::temp_dir().join(format!("ravpdf_prefs_test_{}.json", std::process::id()));
        let prefs = AppPreferences {
            theme_dark: false,
            default_zoom: 1.25,
            js_enabled: false,
            recent_files: vec![PathBuf::from("example.pdf")],
        };
        prefs.save_to_path(&tmp).expect("save prefs");
        let loaded = AppPreferences::load_from_path(&tmp);
        assert!(!loaded.theme_dark);
        assert!((loaded.default_zoom - 1.25).abs() < 1e-6);
        assert!(!loaded.js_enabled);
        assert_eq!(loaded.recent_files, vec![PathBuf::from("example.pdf")]);
        let _ = std::fs::remove_file(&tmp);

        if let Some(cfg) = config_file_path() {
            assert!(cfg.ends_with("preferences.json"));
        }
    }

    #[test]
    fn test_preferences_partial_json_uses_defaults_for_missing_fields() {
        let tmp = std::env::temp_dir().join(format!(
            "ravpdf_prefs_partial_test_{}.json",
            std::process::id()
        ));
        std::fs::write(&tmp, r#"{"theme_dark": false, "default_zoom": 1.5}"#)
            .expect("write partial prefs");
        let loaded = AppPreferences::load_from_path(&tmp);
        assert!(!loaded.theme_dark);
        assert!((loaded.default_zoom - 1.5).abs() < 1e-6);
        assert!(loaded.js_enabled);
        assert!(loaded.recent_files.is_empty());
        let _ = std::fs::remove_file(&tmp);
    }
}
