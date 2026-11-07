use crate::error::AppError;
use crate::i18n::Translator;
use crate::presets;
use crate::tc;
use crate::tray::BadWireTray;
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
    selected_iface: String,
    translator: Translator,
    tray: Option<Handle<BadWireTray>>,
    tray_flag: Option<Arc<AtomicBool>>,
}

impl AppState {
    pub fn new() -> Self {
        AppState(Rc::new(RefCell::new(StateInner {
            presets: presets::load_presets(),
                                      active: false,
                                      current_config: String::new(),
                                      selected_iface: "lo".into(),
                                      translator: Translator::load(),
                                      tray: None,
                                      tray_flag: None,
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
            if let Some(handle) = &inner.tray {
                let _ = handle.update(|_| {});
            }
        }
    }

    pub fn current_config(&self) -> String {
        self.0.borrow().current_config.clone()
    }

    pub fn set_current_config(&self, config: &str) {
        self.0.borrow_mut().current_config = config.to_string();
    }

    pub fn set_selected_iface(&self, iface: &str) {
        self.0.borrow_mut().selected_iface = iface.to_string();
    }

    pub fn get_presets(&self) -> Vec<presets::Preset> {
        self.0.borrow().presets.clone()
    }

    pub fn find_preset(&self, name: &str) -> Option<presets::Preset> {
        self.0.borrow().presets.iter().find(|p| p.name == name).cloned()
    }

    pub fn t(&self, key: &str) -> String {
        self.0.borrow().translator.t(key)
    }

    pub fn t_with(&self, key: &str, args: &[(&str, &str)]) -> String {
        self.0.borrow().translator.t_with(key, args)
    }
    pub fn with_translator<R>(&self, f: impl FnOnce(&Translator) -> R) -> R {
        f(&self.0.borrow().translator)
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
        let defaults = presets::default_presets();
        self.0.borrow_mut().presets = defaults;
        self.save_presets_internal()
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

    pub fn remember_active_iface(&self, iface: &str) {
        if let Some(p) = last_iface_path() {
            let _ = fs::create_dir_all(p.parent().unwrap());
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
        if let Ok(iface) = fs::read_to_string(&p) {
            let iface = iface.trim();
            if !iface.is_empty() {
                if matches!(tc::is_our_qdisc(iface), Ok(true)) {
                    let _ = tc::run_tc(&["qdisc", "del", "dev", iface, "root"]);
                }
            }
        }
        let _ = fs::remove_file(&p);
    }
}

fn last_iface_path() -> Option<PathBuf> {
    let mut p = dirs::config_dir()?;
    p.push("badwire");
    p.push("last_iface");
    Some(p)
}
