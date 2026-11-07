use crate::i18n::Translator;
use serde::{Deserialize, Serialize};
use std::fs;
use std::fs::Permissions;
use std::io;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use thiserror::Error;

pub const MAX_PRESET_NAME_LEN: usize = 64;

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct Preset {
    pub name: String,
    pub delay: String,
    pub jitter: String,
    pub loss: String,
    pub loss_corr: String,
    #[serde(default)]
    pub loss_model: String,
    #[serde(default)]
    pub gemodel_p13: String,
    #[serde(default)]
    pub gemodel_p31: String,
    #[serde(default)]
    pub gemodel_p32: String,
    #[serde(default)]
    pub gemodel_p23: String,
    pub reorder: String,
    pub reorder_corr: String,
    pub corrupt: String,
    pub corrupt_corr: String,
    pub duplicate: String,
    pub duplicate_corr: String,
    #[serde(default)]
    pub limit: String,
    #[serde(default)]
    pub distribution: String,
    #[serde(default)]
    pub rate_value: String,
    #[serde(default)]
    pub rate_unit: String,
    pub user_defined: bool,
}

#[derive(Debug, Serialize, Deserialize)]
struct PresetsFile {
    presets: Vec<Preset>,
}

#[derive(Error, Debug)]
pub enum PresetsError {
    #[error("IO error: {0}")]
    Io(#[from] io::Error),
    #[error("Serialization error: {0}")]
    Serde(#[from] serde_json::Error),
    #[error("Cannot determine config directory")]
    NoConfigDir,
}

impl PresetsError {
    pub fn message(&self, tr: &Translator) -> String {
        match self {
            PresetsError::Io(e) => tr.t_with("error.presets_io", &[("error", &e.to_string())]),
            PresetsError::Serde(e) => {
                tr.t_with("error.presets_serde", &[("error", &e.to_string())])
            }
            PresetsError::NoConfigDir => tr.t("error.no_config_dir"),
        }
    }
}

pub fn validate_preset_name(name: &str) -> Result<(), crate::error::AppError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(crate::error::AppError::EmptyName);
    }
    if name.chars().count() > MAX_PRESET_NAME_LEN {
        return Err(crate::error::AppError::NameTooLong(MAX_PRESET_NAME_LEN));
    }
    if name
        .chars()
        .any(|c| c.is_control() || c == '\0' || c == '/' || c == '\\')
    {
        return Err(crate::error::AppError::InvalidNameChars);
    }
    Ok(())
}

pub fn default_presets() -> Vec<Preset> {
    vec![
        Preset {
            name: "Wi-Fi".into(),
            delay: "2ms".into(),
            jitter: "1ms".into(),
            ..Default::default()
        },
        Preset {
            name: "Mobile Network".into(),
            delay: "100ms".into(),
            jitter: "20ms".into(),
            loss: "5%".into(),
            corrupt: "1%".into(),
            duplicate: "1%".into(),
            ..Default::default()
        },
        Preset {
            name: "Bad Connection".into(),
            delay: "300ms".into(),
            jitter: "50ms".into(),
            loss: "25%".into(),
            loss_corr: "25%".into(),
            ..Default::default()
        },
        Preset {
            name: "Packet Loss 100%".into(),
            delay: "0ms".into(),
            loss: "100%".into(),
            ..Default::default()
        },
    ]
}

fn presets_path() -> Result<PathBuf, PresetsError> {
    let mut path = dirs::config_dir().ok_or(PresetsError::NoConfigDir)?;
    path.push("badwire");
    path.push("presets.json");
    Ok(path)
}

pub fn load_presets() -> Vec<Preset> {
    let path = match presets_path() {
        Ok(p) => p,
        Err(_) => return default_presets(),
    };
    if !path.exists() {
        let defaults = default_presets();
        let _ = save_presets(&defaults);
        return defaults;
    }
    let data = match fs::read_to_string(&path) {
        Ok(d) => d,
        Err(e) => {
            tracing::warn!(error = %e, path = %path.display(), "cannot read presets, using defaults");
            return default_presets();
        }
    };
    match serde_json::from_str::<PresetsFile>(&data) {
        Ok(file) => file.presets,
        Err(e) => {
            tracing::warn!(error = %e, "preset file corrupted, backing up");
            let backup = path.with_extension("json.bak");
            if let Err(rename_err) = fs::rename(&path, &backup) {
                tracing::warn!(error = %rename_err, "failed to back up corrupted presets");
            }
            let defaults = default_presets();
            let _ = save_presets(&defaults);
            tracing::warn!(backup = %backup.display(), "defaults restored");
            defaults
        }
    }
}

pub fn save_presets(presets: &[Preset]) -> Result<(), PresetsError> {
    let path = presets_path()?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
        #[cfg(unix)]
        fs::set_permissions(parent, Permissions::from_mode(0o700))?;
    }
    let file = PresetsFile {
        presets: presets.to_vec(),
    };
    let data = serde_json::to_string_pretty(&file)?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, data)?;
    #[cfg(unix)]
    fs::set_permissions(&tmp, Permissions::from_mode(0o600))?;
    fs::rename(&tmp, &path)?;
    tracing::debug!(path = %path.display(), count = presets.len(), "presets saved");
    Ok(())
}

pub fn export_presets_to_file(
    presets: &[Preset],
    path: &std::path::Path,
) -> Result<(), PresetsError> {
    let file = PresetsFile {
        presets: presets.to_vec(),
    };
    let data = serde_json::to_string_pretty(&file)?;
    fs::write(path, data)?;
    tracing::info!(path = %path.display(), count = presets.len(), "presets exported");
    Ok(())
}

pub fn import_presets_from_file(path: &std::path::Path) -> Result<Vec<Preset>, PresetsError> {
    let data = fs::read_to_string(path)?;
    let parsed: PresetsFile = serde_json::from_str(&data)?;
    tracing::info!(
        path = %path.display(),
        count = parsed.presets.len(),
        "presets imported"
    );
    Ok(parsed.presets)
}

impl Default for Preset {
    fn default() -> Self {
        Self {
            name: String::new(),
            delay: String::new(),
            jitter: String::new(),
            loss: String::new(),
            loss_corr: String::new(),
            loss_model: String::new(),
            gemodel_p13: String::new(),
            gemodel_p31: String::new(),
            gemodel_p32: String::new(),
            gemodel_p23: String::new(),
            reorder: String::new(),
            reorder_corr: String::new(),
            corrupt: String::new(),
            corrupt_corr: String::new(),
            duplicate: String::new(),
            duplicate_corr: String::new(),
            limit: String::new(),
            distribution: String::new(),
            rate_value: String::new(),
            rate_unit: String::new(),
            user_defined: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_presets_count() {
        let d = default_presets();
        assert_eq!(d.len(), 4);
        assert!(d.iter().all(|p| !p.user_defined));
    }

    #[test]
    fn serialization_roundtrip() {
        let mut presets = default_presets();
        presets.push(Preset {
            name: "Custom".into(),
            delay: "300ms".into(),
            limit: "500".into(),
            distribution: "normal".into(),
            rate_value: "1".into(),
            rate_unit: "mbit".into(),
            ..Default::default()
        });
        let json = serde_json::to_value(&presets).unwrap();
        let back: Vec<Preset> = serde_json::from_value(json).unwrap();
        assert_eq!(back.len(), 5);
        assert_eq!(back[4].name, "Custom");
        assert_eq!(back[4].limit, "500");
        assert_eq!(back[4].rate_value, "1");
    }

    #[test]
    fn old_presets_without_new_fields_parse() {
        let json = r#"{"presets":[{
            "name":"Old","delay":"10ms","jitter":"","loss":"","loss_corr":"",
            "reorder":"","reorder_corr":"","corrupt":"","corrupt_corr":"",
            "duplicate":"","duplicate_corr":"","user_defined":true
        }]}"#;
        let parsed: PresetsFile = serde_json::from_str(json).unwrap();
        assert_eq!(parsed.presets[0].limit, "");
        assert_eq!(parsed.presets[0].loss_model, "");
        assert_eq!(parsed.presets[0].rate_value, "");
    }

    #[test]
    fn validate_name_ok() {
        assert!(validate_preset_name("Custom preset").is_ok());
        assert!(validate_preset_name("3G").is_ok());
    }

    #[test]
    fn validate_name_empty() {
        assert!(validate_preset_name("").is_err());
        assert!(validate_preset_name("   ").is_err());
    }

    #[test]
    fn validate_name_too_long() {
        let long = "a".repeat(MAX_PRESET_NAME_LEN + 1);
        assert!(validate_preset_name(&long).is_err());
        let exact = "a".repeat(MAX_PRESET_NAME_LEN);
        assert!(validate_preset_name(&exact).is_ok());
    }

    #[test]
    fn validate_name_forbidden_chars() {
        assert!(validate_preset_name("foo/bar").is_err());
        assert!(validate_preset_name("foo\\bar").is_err());
        assert!(validate_preset_name("foo\nbar").is_err());
        assert!(validate_preset_name("foo\0bar").is_err());
    }

    #[test]
    fn export_import_roundtrip() {
        let tmp = std::env::temp_dir().join("badwire_presets_export_test.json");
        let presets = default_presets();
        export_presets_to_file(&presets, &tmp).unwrap();
        let loaded = import_presets_from_file(&tmp).unwrap();
        assert_eq!(loaded.len(), presets.len());
        assert_eq!(loaded[0].name, presets[0].name);
        let _ = std::fs::remove_file(&tmp);
    }

    #[test]
    fn import_invalid_file_errors() {
        let tmp = std::env::temp_dir().join("badwire_presets_invalid_test.json");
        std::fs::write(&tmp, "not json").unwrap();
        assert!(import_presets_from_file(&tmp).is_err());
        let _ = std::fs::remove_file(&tmp);
    }

    #[test]
    fn import_missing_file_errors() {
        assert!(import_presets_from_file(std::path::Path::new("/no/such/file.json")).is_err());
    }
}