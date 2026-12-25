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
    #[error("cannot write crash recovery marker: {0}")]
    Marker(#[from] std::io::Error),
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
    #[error("Distribution requires jitter to be set")]
    DistributionNeedsJitter,
    #[error("Enable at least one direction (Out/In)")]
    NoDirection,
    #[error("Invalid network interface name: {0}")]
    InvalidIface(String),
    #[error("netem validation: {0:?}")]
    Netem(crate::tc::NetemError),
}

impl AppError {
    pub fn message(&self, tr: &Translator) -> String {
        match self {
            AppError::Tc(e) => e.message(tr),
            AppError::Presets(e) => e.message(tr),
            AppError::Marker(e) => tr.t_with("error.marker", &[("error", &e.to_string())]),
            AppError::BuiltinImmutable => tr.t("error.cannot_overwrite_builtin"),
            AppError::PresetNotFound(n) => {
                tr.t_with("error.preset_not_found_named", &[("name", n)])
            }
            AppError::EmptyName => tr.t("error.preset_name_empty"),
            AppError::NameTooLong(n) => {
                tr.t_with("error.preset_name_too_long", &[("max", &n.to_string())])
            }
            AppError::InvalidNameChars => tr.t("error.preset_name_invalid_chars"),
            AppError::DistributionNeedsJitter => tr.t("error.distribution_needs_jitter"),
            AppError::NoDirection => tr.t("error.no_direction"),
            AppError::InvalidIface(n) => tr.t_with("error.invalid_iface", &[("name", n)]),
            AppError::Netem(e) => e.message(tr),
        }
    }
}
