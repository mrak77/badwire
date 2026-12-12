use crate::config;
use crate::error::AppError;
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
    current_config: String,
    current_command: String,
    selected_iface: String,
    translator: Translator,
    tray: Option<Handle<BadWireTray>>,
    tray_flag: Option<Arc<AtomicBool>>,
    autostop_source: Option<glib::SourceId>,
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
            current_config: String::new(),
            current_command: String::new(),
            selected_iface: "lo".into(),
            translator: Translator::load(),
            tray: None,
            tray_flag: None,
            autostop_source: None,
        })))
    }

    pub fn is_active(&self) -> bool {
        self.0.borrow().active
    }

    pub fn set_active(&self, val: bool) {
        {
            let mut inner = self.0.borrow_mut();
            inner.active = val;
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

    pub fn set_current_config(&self, config: &str) {
        self.0.borrow_mut().current_config = config.to_string();
    }

    /// Полная tc-команда, применённая при последнем запуске (для превью в режиме ON).
    pub fn set_current_command(&self, cmd: &str) {
        self.0.borrow_mut().current_command = cmd.to_string();
    }

    pub fn current_command(&self) -> String {
        self.0.borrow().current_command.clone()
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
        if let Some(handle) = self.0.borrow().tray.as_ref() {
            let _ = handle.update(|_| {});
        }
    }

    /// Обновляет локализованную подпись пункта меню трея (при смене языка).
    pub fn set_tray_show_label(&self, label: &str) {
        if let Some(handle) = self.0.borrow().tray.as_ref() {
            let label = label.to_string();
            let _ = handle.update(move |tray: &mut BadWireTray| {
                tray.show_label = label;
            });
        }
    }

    pub fn set_autostop_timer(&self, source: glib::SourceId) {
        let mut inner = self.0.borrow_mut();
        if let Some(old) = inner.autostop_source.take() {
            old.remove();
        }
        inner.autostop_source = Some(source);
    }

    pub fn cancel_autostop_timer(&self) {
        if let Some(old) = self.0.borrow_mut().autostop_source.take() {
            old.remove();
        }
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
            // При сбое записи откатываем состояние в памяти, чтобы память и
            // диск не разъезжались (зеркалим поведение update_presets).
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

    pub fn remember_active_iface(&self, iface: &str, ingress: bool) {
        if let Some(p) = last_iface_path() {
            if let Some(parent) = p.parent() {
                let _ = fs::create_dir_all(parent);
            }
            if let Ok(data) = serde_json::to_string(&serde_json::json!({
                "iface": iface,
                "ingress": ingress,
            })) {
                let _ = fs::write(&p, data);
            }
        }
    }

    pub fn forget_active_iface(&self) {
        if let Some(p) = last_iface_path() {
            let _ = fs::remove_file(p);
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

fn last_iface_path() -> Option<PathBuf> {
    let mut p = dirs::config_dir()?;
    p.push("badwire");
    p.push("last_iface");
    Some(p)
}

fn parse_marker(content: &str) -> Option<(String, bool)> {
    let content = content.trim();
    if content.is_empty() {
        return None;
    }
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(content) {
        let iface = v.get("iface")?.as_str()?.to_string();
        let ingress = v.get("ingress").and_then(|x| x.as_bool()).unwrap_or(false);
        if !config::is_valid_iface_name(&iface) {
            return None;
        }
        return Some((iface, ingress));
    }
    if !config::is_valid_iface_name(content) {
        return None;
    }
    Some((content.to_string(), false))
}

pub fn cleanup_stale_qdisc() {
    let Some(p) = last_iface_path() else { return };
    let Ok(content) = fs::read_to_string(&p) else {
        return;
    };
    let Some((iface, had_ingress)) = parse_marker(&content) else {
        let _ = fs::remove_file(&p);
        return;
    };
    if !std::path::Path::new("/sys/class/net").join(&iface).exists() {
        let _ = fs::remove_file(&p);
        return;
    }
    let root_ok = match tc::is_our_qdisc(&iface) {
        Ok(false) => true,
        Ok(true) => {
            tracing::info!(iface = %iface, "removing stale badwire qdisc");
            match tc::run_tc(&["qdisc", "del", "dev", &iface, "root"]) {
                Ok(_) => true,
                Err(e) => {
                    tracing::warn!(
                        iface = %iface,
                        error = %e,
                        "failed to remove stale qdisc; marker kept, will retry on next start"
                    );
                    false
                }
            }
        }
        Err(e) => {
            tracing::warn!(
                iface = %iface,
                error = %e,
                "cannot inspect qdisc state; marker kept, will retry on next start"
            );
            return;
        }
    };
    let mut ingress_ok = true;
    if had_ingress {
        let ingress_gone = match tc::run_tc(&["qdisc", "del", "dev", &iface, "ingress"]) {
            Ok(_) => true,
            Err(e) if tc::is_not_found(&e) => {
                tracing::debug!(iface = %iface, "stale ingress qdisc already absent");
                true
            }
            Err(e) => {
                tracing::warn!(
                    iface = %iface,
                    error = %e,
                    "failed to remove stale ingress qdisc; marker kept"
                );
                false
            }
        };
        ingress_ok = ingress_gone;
        if ingress_gone {
            let _ = tc::run_tc(&["qdisc", "del", "dev", tc::IFB_DEV, "root"]);
            let _ = tc::run_tc(&["ip", "link", "del", tc::IFB_DEV]);
        }
    }
    if root_ok && ingress_ok {
        let _ = fs::remove_file(&p);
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
    fn marker_parse_json_and_legacy() {
        assert_eq!(
            parse_marker(r#"{"iface":"eth0","ingress":true}"#),
            Some(("eth0".to_string(), true))
        );
        assert_eq!(
            parse_marker(r#"{"iface":"wlan0","ingress":false}"#),
            Some(("wlan0".to_string(), false))
        );
        assert_eq!(parse_marker("wlan0"), Some(("wlan0".to_string(), false)));
        assert_eq!(parse_marker(""), None);
        assert_eq!(parse_marker("   "), None);
        assert_eq!(parse_marker(r#"{"iface":"","ingress":true}"#), None);
        assert_eq!(parse_marker("-h"), None);
        assert_eq!(parse_marker("eth 0"), None);
        assert_eq!(parse_marker("a".repeat(16).as_str()), None);
        assert_eq!(parse_marker(r#"{"iface":"a;rm","ingress":false}"#), None);
    }
}
