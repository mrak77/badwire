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

    pub fn remember_active_iface(&self, iface: &str) {
        if let Some(p) = last_iface_path() {
            if let Some(parent) = p.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let _ = fs::write(&p, iface);
        }
    }

    pub fn forget_active_iface(&self) {
        if let Some(p) = last_iface_path() {
            let _ = fs::remove_file(p);
        }
    }

    pub fn cleanup_stale_qdisc(&self) {
        let Some(p) = last_iface_path() else { return };
        let Ok(content) = fs::read_to_string(&p) else {
            return;
        };
        let iface = content.trim().to_string();
        if iface.is_empty() {
            let _ = fs::remove_file(&p);
            return;
        }
        match tc::is_our_qdisc(&iface) {
            Ok(false) => {
                let _ = fs::remove_file(&p);
            }
            Ok(true) => {
                tracing::info!(iface = %iface, "removing stale badwire qdisc");
                match tc::run_tc(&["qdisc", "del", "dev", &iface, "root"]) {
                    Ok(_) => {
                        let _ = fs::remove_file(&p);
                    }
                    Err(e) => {
                        tracing::warn!(
                            iface = %iface,
                            error = %e,
                            "failed to remove stale qdisc; marker kept, will retry on next start"
                        );
                    }
                }
            }
            Err(e) => {
                if !std::path::Path::new("/sys/class/net").join(&iface).exists() {
                    let _ = fs::remove_file(&p);
                    return;
                }
                tracing::warn!(
                    iface = %iface,
                    error = %e,
                    "cannot inspect qdisc state; marker kept, will retry on next start"
                );
            }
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
}
