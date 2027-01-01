use crate::config;
use crate::error::AppError;
use crate::fsutil;
use crate::i18n::Translator;
use crate::presets;
use crate::tc;
use crate::tray::BadWireTray;
use gtk::glib;
use ksni::blocking::Handle;
use std::cell::RefCell;
use std::fs;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

#[derive(Clone)]
pub struct AppState(Rc<RefCell<StateInner>>);

struct StateInner {
    presets: Vec<presets::Preset>,
    active: bool,
    active_egress: bool,
    active_ingress: bool,
    active_root_fingerprint: Option<String>,
    current_config: String,
    selected_iface: String,
    translator: Translator,
    tray: Option<Handle<BadWireTray>>,
    tray_flag: Option<Arc<AtomicBool>>,
    autostop_source: Option<glib::SourceId>,
    /// When the armed auto-stop expires; drives the tray tooltip countdown.
    autostop_expires_at: Option<std::time::Instant>,
}

#[derive(Default, Debug)]
pub struct ImportSummary {
    pub imported: usize,
    pub skipped_builtin: Vec<String>,
    pub overwritten: Vec<String>,
}

impl AppState {
    pub fn new() -> Self {
        AppState(Rc::new(RefCell::new(StateInner {
            presets: presets::load_presets(),
            active: false,
            active_egress: false,
            active_ingress: false,
            active_root_fingerprint: None,
            current_config: String::new(),
            selected_iface: "lo".into(),
            translator: Translator::load(),
            tray: None,
            tray_flag: None,
            autostop_source: None,
            autostop_expires_at: None,
        })))
    }

    #[cfg(test)]
    pub fn new_for_test() -> Self {
        AppState(Rc::new(RefCell::new(StateInner {
            presets: presets::default_presets(),
            active: false,
            active_egress: false,
            active_ingress: false,
            active_root_fingerprint: None,
            current_config: String::new(),
            selected_iface: "lo".into(),
            translator: Translator::load(),
            tray: None,
            tray_flag: None,
            autostop_source: None,
            autostop_expires_at: None,
        })))
    }

    pub fn is_active(&self) -> bool {
        self.0.borrow().active
    }

    pub fn set_active(&self, val: bool) {
        {
            let mut inner = self.0.borrow_mut();
            inner.active = val;
            if !val {
                inner.active_root_fingerprint = None;
            }
            if let Some(flag) = &inner.tray_flag {
                flag.store(val, Ordering::Relaxed);
            }
        }
        self.refresh_tray();
    }

    pub fn set_active_egress(&self, val: bool) {
        self.0.borrow_mut().active_egress = val;
    }

    pub fn active_egress(&self) -> bool {
        self.0.borrow().active_egress
    }

    pub fn set_active_ingress(&self, val: bool) {
        self.0.borrow_mut().active_ingress = val;
    }

    pub fn active_ingress(&self) -> bool {
        self.0.borrow().active_ingress
    }

    pub fn set_active_root_fingerprint(&self, fingerprint: Option<String>) {
        self.0.borrow_mut().active_root_fingerprint = fingerprint;
    }

    pub fn active_root_fingerprint(&self) -> Option<String> {
        self.0.borrow().active_root_fingerprint.clone()
    }

    pub fn set_current_config(&self, config: &str) {
        self.0.borrow_mut().current_config = config.to_string();
        self.refresh_tray();
    }

    pub fn current_config(&self) -> String {
        self.0.borrow().current_config.clone()
    }

    pub fn set_selected_iface(&self, iface: &str) {
        self.0.borrow_mut().selected_iface = iface.to_string();
    }

    pub fn get_presets(&self) -> Vec<presets::Preset> {
        self.0.borrow().presets.clone()
    }

    pub fn find_preset(&self, name: &str) -> Option<presets::Preset> {
        self.0
            .borrow()
            .presets
            .iter()
            .find(|p| p.name == name)
            .cloned()
    }

    pub fn t(&self, key: &str) -> String {
        self.0.borrow().translator.t(key)
    }

    pub fn t_with(&self, key: &str, args: &[(&str, &str)]) -> String {
        self.0.borrow().translator.t_with(key, args)
    }

    pub fn error_message(&self, err: &AppError) -> String {
        let inner = self.0.borrow();
        err.message(&inner.translator)
    }

    pub fn set_language(&self, lang: &str) -> bool {
        self.0.borrow_mut().translator.set_language(lang)
    }

    pub fn available_languages(&self) -> Vec<String> {
        self.0.borrow().translator.languages.clone()
    }

    pub fn current_language(&self) -> String {
        self.0.borrow().translator.current_lang.clone()
    }

    pub fn with_translator<R>(&self, f: impl FnOnce(&Translator) -> R) -> R {
        f(&self.0.borrow().translator)
    }

    pub fn attach_tray(&self, handle: Handle<BadWireTray>, flag: Arc<AtomicBool>) {
        let mut inner = self.0.borrow_mut();
        inner.tray = Some(handle);
        inner.tray_flag = Some(flag);
    }

    pub fn shutdown_tray(&self) {
        if let Some(handle) = self.0.borrow_mut().tray.take() {
            let _ = handle.shutdown();
        }
    }

    pub fn refresh_tray(&self) {
        let text = self.tray_tooltip_description();
        if let Some(handle) = self.0.borrow().tray.as_ref() {
            let _ = handle.update(move |tray: &mut BadWireTray| {
                tray.tool_tip_description = text;
            });
        }
    }

    /// Status line for the tray tooltip: interface and active configuration
    /// while the simulation runs (plus the auto-stop countdown when armed),
    /// a localized "off" message otherwise.
    fn tray_tooltip_description(&self) -> String {
        let inner = self.0.borrow();
        if !inner.active {
            return inner.translator.t("tray.tooltip.off");
        }
        let mut text = format!("{}: {}", inner.selected_iface, inner.current_config);
        if let Some(expires) = inner.autostop_expires_at {
            let remaining = expires
                .saturating_duration_since(std::time::Instant::now())
                .as_secs();
            if remaining > 0 {
                let countdown = inner.translator.t_with(
                    "status.autostop_countdown",
                    &[("seconds", &remaining.to_string())],
                );
                text.push_str(&format!(" — {countdown}"));
            }
        }
        text
    }

    /// Обновляет локализованные подписи пунктов меню трея (при смене языка).
    pub fn set_tray_labels(&self, show: &str, start: &str, stop: &str, quit: &str) {
        if let Some(handle) = self.0.borrow().tray.as_ref() {
            let show = show.to_string();
            let start = start.to_string();
            let stop = stop.to_string();
            let quit = quit.to_string();
            let _ = handle.update(move |tray: &mut BadWireTray| {
                tray.show_label = show;
                tray.start_label = start;
                tray.stop_label = stop;
                tray.quit_label = quit;
            });
        }
    }

    pub fn set_autostop_timer(&self, source: glib::SourceId, seconds: u32) {
        let mut inner = self.0.borrow_mut();
        if let Some(old) = inner.autostop_source.take() {
            old.remove();
        }
        inner.autostop_source = Some(source);
        inner.autostop_expires_at =
            Some(std::time::Instant::now() + std::time::Duration::from_secs(u64::from(seconds)));
    }

    pub fn cancel_autostop_timer(&self) {
        let mut inner = self.0.borrow_mut();
        if let Some(old) = inner.autostop_source.take() {
            old.remove();
        }
        inner.autostop_expires_at = None;
    }

    /// Forgets the stored auto-stop source without removing it. Call this
    /// when the one-shot timer fires: GLib destroys it on its own, and a
    /// later removal of the dead id would panic.
    pub fn forget_fired_autostop_timer(&self) {
        self.0.borrow_mut().autostop_source = None;
    }

    fn update_presets<F>(&self, f: F) -> Result<(), AppError>
    where
        F: FnOnce(&mut Vec<presets::Preset>),
    {
        let backup = self.0.borrow().presets.clone();
        {
            let mut inner = self.0.borrow_mut();
            f(&mut inner.presets);
        }
        if let Err(e) = self.save_presets_internal() {
            self.0.borrow_mut().presets = backup;
            return Err(e);
        }
        Ok(())
    }

    fn save_presets_internal(&self) -> Result<(), AppError> {
        let snapshot = self.0.borrow().presets.clone();
        presets::save_presets(&snapshot)?;
        Ok(())
    }

    pub fn reset_to_defaults(&self) -> Result<(), AppError> {
        let backup = self.0.borrow().presets.clone();
        self.0.borrow_mut().presets = presets::default_presets();
        if let Err(e) = self.save_presets_internal() {
            self.0.borrow_mut().presets = backup;
            return Err(e);
        }
        Ok(())
    }

    pub fn upsert_preset(&self, preset: presets::Preset) -> Result<(), AppError> {
        presets::validate_preset_name(&preset.name)?;
        let defaults = presets::default_presets();
        if defaults.iter().any(|d| d.name == preset.name) {
            return Err(AppError::BuiltinImmutable);
        }
        self.update_presets(|ps| {
            ps.retain(|p| p.name != preset.name);
            ps.push(preset);
        })
    }

    pub fn delete_preset(&self, name: &str) -> Result<(), AppError> {
        {
            let inner = self.0.borrow();
            match inner.presets.iter().find(|p| p.name == name) {
                None => return Err(AppError::PresetNotFound(name.into())),
                Some(p) if !p.user_defined => return Err(AppError::BuiltinImmutable),
                _ => {}
            }
        }
        self.update_presets(|ps| ps.retain(|p| p.name != name))
    }

    pub fn import_presets(
        &self,
        imported: Vec<presets::Preset>,
    ) -> Result<ImportSummary, AppError> {
        let defaults = presets::default_presets();
        let mut summary = ImportSummary::default();
        self.update_presets(|current| {
            for mut p in imported {
                p.user_defined = true;
                if presets::validate_preset_name(&p.name).is_err() {
                    tracing::warn!(name = %p.name, "skipping imported preset with invalid name");
                    continue;
                }
                if defaults.iter().any(|d| d.name == p.name) {
                    summary.skipped_builtin.push(p.name.clone());
                    continue;
                }
                if current.iter().any(|c| c.name == p.name && c.user_defined) {
                    summary.overwritten.push(p.name.clone());
                }
                current.retain(|c| c.name != p.name);
                current.push(p);
                summary.imported += 1;
            }
        })?;
        Ok(summary)
    }

    /// Записывает журнал до первого изменяющего сетевую конфигурацию шага.
    /// `setup` показывает, что настройка ещё могла быть прервана.
    pub(crate) fn write_recovery_marker(&self, marker: RecoveryMarker) -> Result<(), AppError> {
        write_marker(&marker)
    }

    pub fn forget_active_iface(&self) -> Result<(), AppError> {
        if let Some(p) = last_iface_path() {
            match fs::remove_file(p) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(AppError::Marker(e)),
            }
        } else {
            Ok(())
        }
    }

    pub fn selected_iface(&self) -> Option<String> {
        let iface = self.0.borrow().selected_iface.clone();
        if iface.is_empty() {
            None
        } else {
            Some(iface)
        }
    }
}

#[cfg(test)]
thread_local! {
    static TEST_LAST_IFACE_PATH: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

#[cfg(test)]
pub fn set_test_last_iface_path(path: PathBuf) {
    TEST_LAST_IFACE_PATH.with(|slot| *slot.borrow_mut() = Some(path));
}

#[cfg(test)]
pub fn clear_test_last_iface_path() {
    TEST_LAST_IFACE_PATH.with(|slot| *slot.borrow_mut() = None);
}

fn last_iface_path() -> Option<PathBuf> {
    #[cfg(test)]
    if let Some(path) = TEST_LAST_IFACE_PATH.with(|slot| slot.borrow().clone()) {
        return Some(path);
    }
    let mut p = dirs::config_dir()?;
    p.push("badwire");
    p.push("last_iface");
    Some(p)
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RecoveryMarker {
    pub(crate) iface: String,
    pub(crate) egress: bool,
    pub(crate) ingress: bool,
    pub(crate) setup: bool,
    pub(crate) ifb_absent: bool,
    pub(crate) ingress_absent: bool,
    #[serde(default)]
    pub(crate) root_fingerprint: Option<String>,
}

fn write_marker(marker: &RecoveryMarker) -> Result<(), AppError> {
    let path = last_iface_path().ok_or_else(|| {
        AppError::Marker(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "config directory is unavailable",
        ))
    })?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(parent, fs::Permissions::from_mode(0o700))?;
        }
    }
    let data = serde_json::to_string(marker).map_err(|e| {
        AppError::Marker(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            e.to_string(),
        ))
    })?;
    fsutil::atomic_write(&path, data.as_bytes())?;
    Ok(())
}

fn parse_marker(content: &str) -> Option<RecoveryMarker> {
    let marker = serde_json::from_str::<RecoveryMarker>(content.trim()).ok()?;
    if !config::is_valid_iface_name(&marker.iface) || (!marker.egress && !marker.ingress) {
        return None;
    }
    Some(marker)
}

pub fn cleanup_stale_qdisc() {
    let Some(p) = last_iface_path() else { return };
    let content = match fs::read(&p) {
        Ok(content) => String::from_utf8_lossy(&content).into_owned(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
        Err(error) => {
            tracing::warn!(path = %p.display(), error = %error, "cannot read recovery marker");
            return;
        }
    };
    let Some(marker) = parse_marker(&content) else {
        match fsutil::backup_file(&p) {
            Ok(backup) => {
                tracing::warn!(
                    path = %p.display(),
                    backup = %backup.display(),
                    "invalid recovery marker backed up"
                );
                if let Err(error) = fs::remove_file(&p) {
                    tracing::warn!(
                        path = %p.display(),
                        error = %error,
                        "invalid recovery marker could not be removed; original kept"
                    );
                }
            }
            Err(error) => {
                tracing::warn!(
                    path = %p.display(),
                    error = %error,
                    "invalid recovery marker preserved; quarantine failed"
                );
            }
        }
        return;
    };
    let RecoveryMarker {
        iface,
        egress,
        ingress,
        setup,
        ifb_absent,
        ingress_absent,
        root_fingerprint,
    } = marker;
    let allow_partial_ifb = setup && ifb_absent;
    let allow_partial_ingress = setup && ingress_absent;

    if !std::path::Path::new("/sys/class/net").join(&iface).exists() {
        if ingress {
            if let Err(e) = tc::delete_stale_ifb(allow_partial_ifb) {
                tracing::warn!(iface = %iface, error = %e, "cannot safely clean stale IFB; marker kept");
                return;
            }
        }
        if let Err(error) = fs::remove_file(&p) {
            tracing::warn!(path = %p.display(), error = %error, "could not remove recovery marker");
        }
        return;
    }

    let mut clean = true;
    if egress {
        if let Err(e) = tc::delete_our_root(&iface, root_fingerprint.as_deref()) {
            tracing::warn!(iface = %iface, error = %e, "cannot safely remove stale root qdisc; marker kept");
            clean = false;
        }
    }
    if ingress {
        match tc::delete_stale_ingress(&iface, allow_partial_ingress, allow_partial_ifb) {
            Ok(()) => {
                if let Err(e) = tc::delete_stale_ifb(allow_partial_ifb) {
                    tracing::warn!(iface = %iface, error = %e, "cannot safely remove stale IFB; marker kept");
                    clean = false;
                }
            }
            Err(e) => {
                tracing::warn!(iface = %iface, error = %e, "cannot safely remove stale ingress; marker kept");
                clean = false;
            }
        }
    }
    if clean {
        if let Err(error) = fs::remove_file(&p) {
            tracing::warn!(path = %p.display(), error = %error, "could not remove recovery marker");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn import_summary_default() {
        let s = ImportSummary::default();
        assert_eq!(s.imported, 0);
        assert!(s.skipped_builtin.is_empty());
        assert!(s.overwritten.is_empty());
    }

    #[test]
    fn marker_parse_current_format_only() {
        let marker = RecoveryMarker {
            iface: "eth0".to_string(),
            egress: true,
            ingress: true,
            setup: true,
            ifb_absent: true,
            ingress_absent: false,
            root_fingerprint: Some("fingerprint".into()),
        };
        let encoded = serde_json::to_string(&marker).unwrap();
        assert_eq!(parse_marker(&encoded), Some(marker));

        for content in [
            "",
            "   ",
            "wlan0",
            r#"{"iface":"eth0","ingress":true}"#,
            r#"{"iface":"-h","egress":true,"ingress":false,"setup":false,"ifb_absent":true,"ingress_absent":true}"#,
            r#"{"iface":"eth0","egress":false,"ingress":false,"setup":false,"ifb_absent":true,"ingress_absent":true}"#,
        ] {
            assert_eq!(parse_marker(content), None);
        }
        assert_eq!(parse_marker("a".repeat(16).as_str()), None);
    }

    #[test]
    fn invalid_recovery_marker_is_quarantined() {
        let directory = tempfile::tempdir().unwrap();
        let marker = directory.path().join("last_iface");
        fs::write(&marker, b"\xffnot json").unwrap();
        set_test_last_iface_path(marker.clone());
        cleanup_stale_qdisc();
        assert!(!marker.exists());
        let backup = fs::read_dir(directory.path())
            .unwrap()
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .find(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with(".badwire-backup-"))
            })
            .expect("invalid marker backup was not created");
        assert_eq!(fs::read(backup).unwrap(), b"\xffnot json");
        clear_test_last_iface_path();
    }

    fn preset_test_context() -> (tempfile::TempDir, AppState) {
        let directory = tempfile::tempdir().unwrap();
        crate::presets::set_test_presets_path(directory.path().join("presets.json"));
        let state = AppState::new();
        (directory, state)
    }

    #[test]
    fn upsert_rejects_builtin_and_persists_user_preset() {
        let (_dir, state) = preset_test_context();
        let builtin = presets::default_presets().into_iter().next().unwrap();
        assert!(matches!(
            state.upsert_preset(builtin),
            Err(AppError::BuiltinImmutable)
        ));
        assert!(state
            .upsert_preset(presets::Preset {
                name: String::new(),
                ..Default::default()
            })
            .is_err());
        state
            .upsert_preset(presets::Preset {
                name: "Mine".into(),
                delay: "10ms".into(),
                user_defined: true,
                ..Default::default()
            })
            .unwrap();
        assert!(state.get_presets().iter().any(|p| p.name == "Mine"));
        let reloaded = AppState::new();
        assert!(reloaded
            .get_presets()
            .iter()
            .any(|p| p.name == "Mine" && p.delay == "10ms"));
        crate::presets::clear_test_presets_path();
    }

    #[test]
    fn delete_rejects_builtin_and_missing_and_removes_user_preset() {
        let (_dir, state) = preset_test_context();
        let builtin_name = presets::default_presets()[0].name.clone();
        assert!(matches!(
            state.delete_preset(&builtin_name),
            Err(AppError::BuiltinImmutable)
        ));
        assert!(matches!(
            state.delete_preset("NoSuchPreset"),
            Err(AppError::PresetNotFound(_))
        ));
        state
            .upsert_preset(presets::Preset {
                name: "Gone".into(),
                user_defined: true,
                ..Default::default()
            })
            .unwrap();
        state.delete_preset("Gone").unwrap();
        assert!(!state.get_presets().iter().any(|p| p.name == "Gone"));
        let reloaded = AppState::new();
        assert!(!reloaded.get_presets().iter().any(|p| p.name == "Gone"));
        crate::presets::clear_test_presets_path();
    }

    #[test]
    fn reset_to_defaults_drops_user_presets() {
        let (_dir, state) = preset_test_context();
        state
            .upsert_preset(presets::Preset {
                name: "Temp".into(),
                user_defined: true,
                ..Default::default()
            })
            .unwrap();
        state.reset_to_defaults().unwrap();
        assert!(!state.get_presets().iter().any(|p| p.name == "Temp"));
        assert_eq!(state.get_presets().len(), presets::default_presets().len());
        let reloaded = AppState::new();
        assert!(!reloaded.get_presets().iter().any(|p| p.name == "Temp"));
        crate::presets::clear_test_presets_path();
    }

    #[test]
    fn import_skips_builtins_and_invalid_names_and_overwrites_user_presets() {
        let (_dir, state) = preset_test_context();
        let builtin_name = presets::default_presets()[0].name.clone();
        let summary = state
            .import_presets(vec![
                presets::Preset {
                    name: builtin_name.clone(),
                    ..Default::default()
                },
                presets::Preset {
                    name: String::new(),
                    ..Default::default()
                },
                presets::Preset {
                    name: "Imp".into(),
                    delay: "1ms".into(),
                    ..Default::default()
                },
            ])
            .unwrap();
        assert_eq!(summary.imported, 1);
        assert_eq!(summary.skipped_builtin, vec![builtin_name]);
        assert!(summary.overwritten.is_empty());

        let summary2 = state
            .import_presets(vec![presets::Preset {
                name: "Imp".into(),
                delay: "2ms".into(),
                user_defined: false,
                ..Default::default()
            }])
            .unwrap();
        assert_eq!(summary2.imported, 1);
        assert_eq!(summary2.overwritten, vec!["Imp".to_string()]);
        let imp = state.find_preset("Imp").unwrap();
        assert!(imp.user_defined);
        assert_eq!(imp.delay, "2ms");
        crate::presets::clear_test_presets_path();
    }

    #[test]
    fn stale_marker_for_missing_iface_is_removed() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("last_iface");
        set_test_last_iface_path(path.clone());
        write_marker(&RecoveryMarker {
            iface: "no-such-iface".into(),
            egress: true,
            ingress: false,
            setup: true,
            ifb_absent: true,
            ingress_absent: true,
            root_fingerprint: Some("fingerprint".into()),
        })
        .unwrap();
        assert!(path.exists());
        cleanup_stale_qdisc();
        assert!(!path.exists());
        clear_test_last_iface_path();
    }
}
