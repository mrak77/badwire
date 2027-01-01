use crate::fsutil;
use crate::i18n::Translator;
use crate::parameter_entries::Dir;
use serde::{Deserialize, Serialize};
use std::fs;
use std::fs::Permissions;
use std::io;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use thiserror::Error;

pub const MAX_PRESET_NAME_LEN: usize = 64;

#[derive(Debug, Serialize, Deserialize, Clone, Default)]
pub struct Preset {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub delay: String,
    #[serde(default)]
    pub jitter: String,
    #[serde(default)]
    pub loss: String,
    #[serde(default)]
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
    #[serde(default)]
    pub reorder: String,
    #[serde(default)]
    pub reorder_corr: String,
    #[serde(default)]
    pub corrupt: String,
    #[serde(default)]
    pub corrupt_corr: String,
    #[serde(default)]
    pub duplicate: String,
    #[serde(default)]
    pub duplicate_corr: String,
    #[serde(default)]
    pub limit: String,
    #[serde(default)]
    pub distribution: String,
    #[serde(default)]
    pub rate_value: String,
    #[serde(default)]
    pub rate_unit: String,
    #[serde(default)]
    pub dir_delay: Dir,
    #[serde(default)]
    pub dir_loss: Dir,
    #[serde(default)]
    pub dir_reorder: Dir,
    #[serde(default)]
    pub dir_corrupt: Dir,
    #[serde(default)]
    pub dir_duplicate: Dir,
    #[serde(default)]
    pub dir_limit: Dir,
    #[serde(default)]
    pub dir_rate: Dir,
    #[serde(default)]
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

impl Preset {
    pub fn from_params(name: &str, params: &crate::parameter_entries::ParsedParams) -> Self {
        let ms = |v: Option<&String>| v.map_or(String::new(), |s| format!("{}ms", s));
        let pct = |v: Option<&String>| v.map_or(String::new(), |s| format!("{}%", s));
        Preset {
            name: name.to_string(),
            delay: format!("{}ms", params.delay),
            jitter: ms(params.jitter.as_ref()),
            loss: pct(params.loss.as_ref()),
            loss_corr: pct(params.loss_corr.as_ref()),
            loss_model: params.loss_model.clone().unwrap_or_default(),
            gemodel_p13: pct(params.gemodel_p13.as_ref()),
            gemodel_p31: pct(params.gemodel_p31.as_ref()),
            gemodel_p32: pct(params.gemodel_p32.as_ref()),
            gemodel_p23: pct(params.gemodel_p23.as_ref()),
            reorder: pct(params.reorder.as_ref()),
            reorder_corr: pct(params.reorder_corr.as_ref()),
            corrupt: pct(params.corrupt.as_ref()),
            corrupt_corr: pct(params.corrupt_corr.as_ref()),
            duplicate: pct(params.duplicate.as_ref()),
            duplicate_corr: pct(params.duplicate_corr.as_ref()),
            limit: params.limit.clone().unwrap_or_default(),
            distribution: params.distribution.clone().unwrap_or_default(),
            rate_value: params.rate_value.clone().unwrap_or_default(),
            rate_unit: params.rate_unit.clone().unwrap_or_default(),
            dir_delay: params.dir_delay,
            dir_loss: params.dir_loss,
            dir_reorder: params.dir_reorder,
            dir_corrupt: params.dir_corrupt,
            dir_duplicate: params.dir_duplicate,
            dir_limit: params.dir_limit,
            dir_rate: params.dir_rate,
            user_defined: true,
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

pub const DEFAULT_PRESET_NAME: &str = "Mobile Network";
const LEGACY_DEFAULT_PRESET_NAME: &str = "Default";
/// The built-in default preset used to carry this name; saved copies in
/// user presets.json are migrated to the current name.
const RENAMED_DEFAULT_PRESET: &str = "Mobile Network (Default)";

const EMBEDDED_PRESETS_JSON: &str = include_str!("../presets/builtin.json");

pub fn default_presets() -> Vec<Preset> {
    match serde_json::from_str::<PresetsFile>(EMBEDDED_PRESETS_JSON) {
        Ok(file) => file.presets,
        Err(e) => {
            tracing::error!(error = %e, "embedded builtin presets failed to parse");
            Vec::new()
        }
    }
}

pub fn default_preset() -> Preset {
    default_presets()
        .into_iter()
        .find(|p| p.name == DEFAULT_PRESET_NAME)
        .unwrap_or_else(|| Preset {
            name: DEFAULT_PRESET_NAME.into(),
            ..Default::default()
        })
}

fn migrate_legacy_defaults(presets: &mut [Preset]) {
    let default = default_preset();
    for p in presets.iter_mut() {
        if p.name == LEGACY_DEFAULT_PRESET_NAME && !p.user_defined {
            *p = default.clone();
        }
    }
    // Rename the older built-in default name in place, but only while the
    // current name is free, so an upgrade never ends up with two defaults.
    if !presets.iter().any(|p| p.name == DEFAULT_PRESET_NAME) {
        if let Some(p) = presets
            .iter_mut()
            .find(|p| p.name == RENAMED_DEFAULT_PRESET && !p.user_defined)
        {
            p.name = DEFAULT_PRESET_NAME.to_string();
        }
    }
}

#[cfg(test)]
thread_local! {
    static TEST_PRESETS_PATH: std::cell::RefCell<Option<PathBuf>> =
        const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
pub fn set_test_presets_path(path: PathBuf) {
    TEST_PRESETS_PATH.with(|slot| *slot.borrow_mut() = Some(path));
}

#[cfg(test)]
pub fn clear_test_presets_path() {
    TEST_PRESETS_PATH.with(|slot| *slot.borrow_mut() = None);
}

fn presets_path() -> Result<PathBuf, PresetsError> {
    #[cfg(test)]
    if let Some(path) = TEST_PRESETS_PATH.with(|slot| slot.borrow().clone()) {
        return Ok(path);
    }
    let mut path = dirs::config_dir().ok_or(PresetsError::NoConfigDir)?;
    path.push("badwire");
    path.push("presets.json");
    Ok(path)
}

pub fn load_presets() -> Vec<Preset> {
    match presets_path() {
        Ok(p) => load_presets_from(&p),
        Err(_) => default_presets(),
    }
}

fn load_presets_from(path: &std::path::Path) -> Vec<Preset> {
    if !path.exists() {
        let defaults = default_presets();
        let _ = save_presets_to(&defaults, path);
        return defaults;
    }
    let data = match fs::read_to_string(path) {
        Ok(d) => d,
        Err(e) => {
            tracing::warn!(error = %e, path = %path.display(), "cannot read presets, using defaults");
            return default_presets();
        }
    };
    match serde_json::from_str::<PresetsFile>(&data) {
        Ok(mut file) => {
            migrate_legacy_defaults(&mut file.presets);
            if !file.presets.iter().any(|p| p.name == DEFAULT_PRESET_NAME) {
                file.presets.insert(0, default_preset());
            }
            file.presets
        }
        Err(e) => {
            tracing::warn!(error = %e, "preset file corrupted, backing up");
            match fsutil::backup_file(path) {
                Ok(backup) => {
                    tracing::warn!(backup = %backup.display(), "corrupted presets preserved");
                }
                Err(backup_error) => {
                    tracing::warn!(error = %backup_error, "failed to back up corrupted presets");
                }
            }
            let defaults = default_presets();
            if let Err(save_error) = save_presets_to(&defaults, path) {
                tracing::warn!(error = %save_error, "failed to restore default presets");
            }
            defaults
        }
    }
}

pub fn save_presets(presets: &[Preset]) -> Result<(), PresetsError> {
    let path = presets_path()?;
    save_presets_to(presets, &path)
}

fn save_presets_to(presets: &[Preset], path: &std::path::Path) -> Result<(), PresetsError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
        #[cfg(unix)]
        fs::set_permissions(parent, Permissions::from_mode(0o700))?;
    }
    let file = PresetsFile {
        presets: presets.to_vec(),
    };
    let data = serde_json::to_string_pretty(&file)?;
    fsutil::atomic_write(path, data.as_bytes())?;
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
    fsutil::atomic_write(path, data.as_bytes())?;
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

fn startup_preset_path() -> Option<PathBuf> {
    let mut path = dirs::config_dir()?;
    path.push("badwire");
    path.push("startup_preset");
    Some(path)
}

/// Name of the preset selected at application startup, if one was marked.
pub fn load_startup_preset() -> Option<String> {
    load_startup_preset_from(&startup_preset_path()?)
}

fn load_startup_preset_from(path: &std::path::Path) -> Option<String> {
    let name = fs::read_to_string(path).ok()?.trim().to_string();
    if name.is_empty() {
        return None;
    }
    // The built-in default preset was renamed; keep old configs pointing
    // at the old name working.
    if name == RENAMED_DEFAULT_PRESET {
        return Some(DEFAULT_PRESET_NAME.to_string());
    }
    Some(name)
}

/// Marks `name` as the preset to select at startup.
pub fn save_startup_preset(name: &str) -> Result<(), PresetsError> {
    let path = startup_preset_path().ok_or(PresetsError::NoConfigDir)?;
    save_startup_preset_to(&path, name)
}

fn save_startup_preset_to(path: &std::path::Path, name: &str) -> Result<(), PresetsError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
        #[cfg(unix)]
        fs::set_permissions(parent, Permissions::from_mode(0o700))?;
    }
    fsutil::atomic_write(path, name.as_bytes())?;
    Ok(())
}

/// Removes the startup preset selection; a missing file is not an error.
pub fn clear_startup_preset() {
    if let Some(path) = startup_preset_path() {
        clear_startup_preset_at(&path);
    }
}

fn clear_startup_preset_at(path: &std::path::Path) {
    match fs::remove_file(path) {
        Ok(()) => tracing::debug!(path = %path.display(), "startup preset cleared"),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => tracing::warn!(error = %e, "could not clear startup preset"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_presets_count() {
        let d = default_presets();
        assert_eq!(d.len(), 11);
        assert!(d.iter().all(|p| !p.user_defined));
    }

    #[test]
    fn embedded_builtin_presets_parse() {
        let d = default_presets();
        assert!(!d.is_empty());
        assert!(d.iter().any(|p| p.name == DEFAULT_PRESET_NAME));
        let mut seen = std::collections::HashSet::new();
        for p in &d {
            assert!(
                validate_preset_name(&p.name).is_ok(),
                "invalid builtin preset name: {}",
                p.name
            );
            assert!(seen.insert(p.name.clone()), "duplicate: {}", p.name);
        }
    }

    #[test]
    fn legacy_default_preset_migrated() {
        let mut presets = vec![
            Preset {
                name: LEGACY_DEFAULT_PRESET_NAME.into(),
                delay: "50ms".into(),
                ..Default::default()
            },
            Preset {
                name: "My Preset".into(),
                delay: "10ms".into(),
                user_defined: true,
                ..Default::default()
            },
        ];
        migrate_legacy_defaults(&mut presets);
        assert_eq!(presets[0].name, DEFAULT_PRESET_NAME);
        assert_eq!(presets[0].delay, "60ms");
        assert_eq!(presets[1].name, "My Preset");
    }

    #[test]
    fn user_defined_legacy_name_not_migrated() {
        let mut presets = vec![Preset {
            name: LEGACY_DEFAULT_PRESET_NAME.into(),
            delay: "10ms".into(),
            user_defined: true,
            ..Default::default()
        }];
        migrate_legacy_defaults(&mut presets);
        assert_eq!(presets[0].name, LEGACY_DEFAULT_PRESET_NAME);
        assert_eq!(presets[0].delay, "10ms");
    }

    #[test]
    fn all_default_presets_build_valid_netem_args() {
        for preset in default_presets() {
            let params = crate::parameter_entries::ParsedParams::from_preset(&preset);
            assert!(
                crate::tc::build_netem_args(&params).is_ok(),
                "preset '{}' failed validation",
                preset.name
            );
        }
    }

    #[test]
    fn default_preset_is_outdoor_mobile_profile() {
        let params = crate::parameter_entries::ParsedParams::from_preset(&default_preset());
        let args = crate::tc::build_netem_args(&params).unwrap();
        assert_eq!(
            args,
            vec![
                "delay",
                "60ms",
                "25ms",
                "distribution",
                "paretonormal",
                "loss",
                "gemodel",
                "0.5",
                "10",
                "30",
                "0.5",
                "reorder",
                "0.5",
                "duplicate",
                "0.5",
            ]
        );
    }

    #[test]
    fn presets_save_load_roundtrip() {
        let dir = std::env::temp_dir().join("badwire_test_rt");
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("presets.json");
        let presets = default_presets();
        save_presets_to(&presets, &path).unwrap();
        let loaded = load_presets_from(&path);
        assert_eq!(loaded.len(), presets.len());
        assert_eq!(loaded[0].name, presets[0].name);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn presets_corrupted_file_backed_up_and_defaults_restored() {
        let dir = std::env::temp_dir().join("badwire_test_corrupt");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("presets.json");
        std::fs::write(&path, "{ not json").unwrap();
        let loaded = load_presets_from(&path);
        assert_eq!(loaded.len(), default_presets().len());
        let backup = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .find(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with(".badwire-backup-"))
            })
            .expect("unique corrupted-presets backup was not created");
        assert_eq!(std::fs::read(backup).unwrap(), b"{ not json");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn presets_load_migrates_legacy_default() {
        let dir = std::env::temp_dir().join("badwire_test_migrate");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("presets.json");
        let old = r#"{"presets":[
            {"name":"Default","delay":"50ms","user_defined":false},
            {"name":"Mine","delay":"10ms","user_defined":true}
        ]}"#;
        std::fs::write(&path, old).unwrap();
        let loaded = load_presets_from(&path);
        assert_eq!(loaded[0].name, DEFAULT_PRESET_NAME);
        assert_eq!(loaded[1].name, "Mine");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn presets_missing_file_creates_defaults() {
        let dir = std::env::temp_dir().join("badwire_test_missing");
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("presets.json");
        let loaded = load_presets_from(&path);
        assert_eq!(loaded.len(), default_presets().len());
        assert!(path.exists());
        let _ = std::fs::remove_dir_all(&dir);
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
        assert_eq!(back.len(), presets.len());
        let last = back.last().unwrap();
        assert_eq!(last.name, "Custom");
        assert_eq!(last.limit, "500");
        assert_eq!(last.rate_value, "1");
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

    #[test]
    fn preset_dirs_legacy_and_roundtrip() {
        let old: Preset = serde_json::from_str(r#"{"name":"X","delay":"50ms"}"#).unwrap();
        assert_eq!(old.dir_delay, Dir::Both);
        assert_eq!(old.dir_rate, Dir::Both);
        let p = Preset {
            name: "Y".into(),
            delay: "50".into(),
            dir_loss: Dir::In,
            dir_rate: Dir::None,
            ..Default::default()
        };
        let s = serde_json::to_string(&p).unwrap();
        let back: Preset = serde_json::from_str(&s).unwrap();
        assert_eq!(back.dir_loss, Dir::In);
        assert_eq!(back.dir_rate, Dir::None);
        assert_eq!(back.dir_delay, Dir::Both);
    }

    #[test]
    fn startup_preset_roundtrip_and_clear() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("startup_preset");
        assert!(load_startup_preset_from(&path).is_none());
        save_startup_preset_to(&path, "Wi-Fi").unwrap();
        assert_eq!(load_startup_preset_from(&path).as_deref(), Some("Wi-Fi"));
        clear_startup_preset_at(&path);
        assert!(load_startup_preset_from(&path).is_none());
        assert!(!path.exists());
        // Clearing twice is not an error.
        clear_startup_preset_at(&path);
    }

    #[test]
    fn startup_preset_blank_treated_as_unset() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("startup_preset");
        std::fs::write(&path, "  \n").unwrap();
        assert!(load_startup_preset_from(&path).is_none());
    }

    #[test]
    fn startup_preset_old_default_name_migrates() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("startup_preset");
        save_startup_preset_to(&path, RENAMED_DEFAULT_PRESET).unwrap();
        assert_eq!(
            load_startup_preset_from(&path).as_deref(),
            Some(DEFAULT_PRESET_NAME)
        );
    }

    #[test]
    fn renamed_default_preset_migrated_without_duplicates() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("presets.json");
        std::fs::write(
            &path,
            r#"{"presets":[
            {"name":"Mobile Network (Default)","delay":"60ms","user_defined":false},
            {"name":"Mine","delay":"10ms","user_defined":true}
        ]}"#,
        )
        .unwrap();
        let loaded = load_presets_from(&path);
        assert_eq!(loaded[0].name, DEFAULT_PRESET_NAME);
        assert!(!loaded.iter().any(|p| p.name == RENAMED_DEFAULT_PRESET));
        assert_eq!(
            loaded
                .iter()
                .filter(|p| p.name == DEFAULT_PRESET_NAME)
                .count(),
            1
        );
    }
}
