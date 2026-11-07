use crate::i18n::Translator;
use crate::presets::PresetsError;
use crate::tc::TcError;
use thiserror::Error;

#[derive(Error, Debug)]
pub enum AppError {
    #[error("tc error: {0}")]
    Tc(#[from] TcError),
    #[error("presets error: {0}")]
    Presets(#[from] PresetsError),
    #[error("Built-in presets cannot be modified")]
    BuiltinImmutable,
    #[error("Preset '{0}' not found")]
    PresetNotFound(String),
    #[error("Preset name cannot be empty")]
    EmptyName,
    #[error("Preset name too long (max {0} chars)")]
    NameTooLong(usize),
    #[error("Preset name contains forbidden characters")]
    InvalidNameChars,
    #[error("Invalid input: {0}")]
    Validation(String),
}

impl AppError {
    pub fn message(&self, tr: &Translator) -> String {
        match self {
            AppError::Tc(e) => e.message(tr),
            AppError::Presets(e) => e.message(tr),
            AppError::BuiltinImmutable => tr.t("error.cannot_overwrite_builtin"),
            AppError::PresetNotFound(n) => tr.t_with("error.preset_not_found_named", &[("name", n)]),
            AppError::EmptyName => tr.t("error.preset_name_empty"),
            AppError::NameTooLong(n) => {
                tr.t_with("error.preset_name_too_long", &[("max", &n.to_string())])
            }
            AppError::InvalidNameChars => tr.t("error.preset_name_invalid_chars"),
            AppError::Validation(m) => m.clone(),
        }
    }
}

impl From<String> for AppError {
    fn from(s: String) -> Self {
        AppError::Validation(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn tr() -> Translator {
        Translator::from_map("en", HashMap::new())
    }

    #[test]
    fn fallback_message_for_empty_name() {
        assert_eq!(AppError::EmptyName.message(&tr()), "error.preset_name_empty");
    }

    #[test]
    fn named_not_found_uses_template() {
        let mut m = HashMap::new();
        m.insert(
            "error.preset_not_found_named".into(),
                 "Preset '{name}' not found.".into(),
        );
        let t = Translator::from_map("en", m);
        assert_eq!(
            AppError::PresetNotFound("X".into()).message(&t),
                   "Preset 'X' not found."
        );
    }
}
