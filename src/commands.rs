use crate::config;
use crate::error::AppError;
use crate::parameter_entries::ParsedParams;
use crate::state::AppState;
use crate::tc;

pub enum Command {
    Start {
        iface: String,
        params: Box<ParsedParams>,
    },
    Stop {
        iface: String,
    },
}

pub enum Outcome {
    Started { description: String },
    Stopped,
}

impl Command {
    pub fn build_tc_args(&self) -> Result<Vec<String>, AppError> {
        match self {
            Command::Start { iface, params } => {
                if !config::is_valid_iface_name(iface) {
                    return Err(AppError::InvalidIface(iface.clone()));
                }
                if let Some(dist) = &params.distribution {
                    let has_jitter = params
                        .jitter
                        .as_deref()
                        .map(|j| !j.trim().is_empty())
                        .unwrap_or(false);
                    if !dist.is_empty() && !has_jitter {
                        return Err(AppError::DistributionNeedsJitter);
                    }
                }
                let mut args: Vec<String> = vec![
                    "qdisc".into(),
                    "replace".into(),
                    "dev".into(),
                    iface.clone(),
                    "root".into(),
                    "handle".into(),
                    format!("{}:", tc::BADWIRE_HANDLE),
                    "netem".into(),
                ];
                let netem_args = tc::build_netem_args(params).map_err(AppError::Validation)?;
                args.extend(netem_args);
                Ok(args)
            }
            Command::Stop { iface } => {
                if !config::is_valid_iface_name(iface) {
                    return Err(AppError::InvalidIface(iface.clone()));
                }
                Ok(vec![
                    "qdisc".into(),
                    "del".into(),
                    "dev".into(),
                    iface.clone(),
                    "root".into(),
                ])
            }
        }
    }

    pub fn execute(self, state: &AppState) -> Result<Outcome, AppError> {
        let tc_args = self.build_tc_args()?;
        let slice: Vec<&str> = tc_args.iter().map(|s| s.as_str()).collect();
        tracing::info!(args = ?slice, "executing tc");
        tc::run_tc(&slice)?;

        match self {
            Command::Start { iface, params } => {
                state.set_active(true);
                state.set_selected_iface(&iface);
                state.remember_active_iface(&iface);
                let description = params.describe(&|k| state.t(k));
                state.set_current_config(&description);
                state.set_current_command(&format!("tc {}", tc_args.join(" ")));
                Ok(Outcome::Started { description })
            }
            Command::Stop { .. } => {
                state.set_active(false);
                state.forget_active_iface();
                state.set_current_config(&state.t("status.no_config"));
                state.set_current_command("");
                Ok(Outcome::Stopped)
            }
        }
    }
}

pub fn stop_netem(state: &AppState, iface: &str) -> Result<(), AppError> {
    Command::Stop {
        iface: iface.to_string(),
    }
    .execute(state)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn start_cmd(iface: &str, params: ParsedParams) -> Command {
        Command::Start {
            iface: iface.into(),
            params: Box::new(params),
        }
    }

    fn str_refs(args: &[String]) -> Vec<&str> {
        args.iter().map(String::as_str).collect()
    }

    #[test]
    fn start_builds_full_tc_command() {
        let args = start_cmd(
            "eth0",
            ParsedParams {
                delay: "100".into(),
                ..Default::default()
            },
        )
        .build_tc_args()
        .unwrap();
        assert_eq!(
            str_refs(&args),
            vec![
                "qdisc", "replace", "dev", "eth0", "root", "handle", "bad0:", "netem", "delay",
                "100ms"
            ]
        );
    }

    #[test]
    fn stop_builds_del_command() {
        let cmd = Command::Stop {
            iface: "wlan0".into(),
        };
        let args = cmd.build_tc_args().unwrap();
        assert_eq!(
            str_refs(&args),
            vec!["qdisc", "del", "dev", "wlan0", "root"]
        );
    }

    #[test]
    fn rejects_invalid_iface() {
        let empty = start_cmd(
            "",
            ParsedParams {
                delay: "50".into(),
                ..Default::default()
            },
        );
        assert!(matches!(
            empty.build_tc_args(),
            Err(AppError::InvalidIface(_))
        ));
        let dash = Command::Stop { iface: "-h".into() };
        assert!(matches!(
            dash.build_tc_args(),
            Err(AppError::InvalidIface(_))
        ));
    }

    #[test]
    fn distribution_without_jitter_rejected() {
        let p = ParsedParams {
            delay: "100".into(),
            distribution: Some("normal".into()),
            ..Default::default()
        };
        assert!(matches!(
            start_cmd("eth0", p).build_tc_args(),
            Err(AppError::DistributionNeedsJitter)
        ));
    }

    #[test]
    fn netem_params_appended_after_netem_keyword() {
        let p = ParsedParams {
            delay: "50".into(),
            jitter: Some("5".into()),
            loss: Some("1".into()),
            rate_value: Some("2".into()),
            rate_unit: Some("mbit".into()),
            ..Default::default()
        };
        let cmd = start_cmd("eth0", p);
        let args = cmd.build_tc_args().unwrap();
        assert_eq!(
            str_refs(&args),
            vec![
                "qdisc", "replace", "dev", "eth0", "root", "handle", "bad0:", "netem", "delay",
                "50ms", "5ms", "loss", "random", "1", "rate", "2mbit"
            ]
        );
    }
}
