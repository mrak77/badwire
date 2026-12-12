use crate::config;
use crate::error::AppError;
use crate::parameter_entries::{side_has_groups, side_params, ParsedParams, Side};
use crate::state::AppState;
use crate::tc;
use std::fs;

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

type Step = (Vec<String>, bool);

fn validate_start(iface: &str, params: &ParsedParams) -> Result<(), AppError> {
    if !config::is_valid_iface_name(iface) {
        return Err(AppError::InvalidIface(iface.to_string()));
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
    let out_ok = side_has_groups(params, Side::Out);
    let in_ok = iface != "lo" && side_has_groups(params, Side::In);
    if !out_ok && !in_ok {
        return Err(AppError::NoDirection);
    }
    Ok(())
}

fn root_qdisc_args(iface: &str, netem_args: &[String]) -> Vec<String> {
    let mut args: Vec<String> = vec![
        "qdisc".into(),
        "replace".into(),
        "dev".into(),
        iface.into(),
        "root".into(),
        "handle".into(),
        format!("{}:", tc::BADWIRE_HANDLE),
        "netem".into(),
    ];
    args.extend(netem_args.iter().cloned());
    args
}

/// (args, fatal): fatal-шаг прерывает последовательность, нетерминальный — только warn.
fn ifb_setup_steps(iface: &str, netem_args: &[String], mtu: Option<u32>) -> Vec<Step> {
    let mut steps: Vec<Step> = vec![
        (vec!["modprobe".into(), "ifb".into()], false),
        (
            vec!["ip".into(), "link".into(), "del".into(), tc::IFB_DEV.into()],
            false,
        ),
        (
            vec![
                "ip".into(),
                "link".into(),
                "add".into(),
                tc::IFB_DEV.into(),
                "type".into(),
                "ifb".into(),
            ],
            true,
        ),
    ];
    if let Some(m) = mtu {
        steps.push((
            vec![
                "ip".into(),
                "link".into(),
                "set".into(),
                tc::IFB_DEV.into(),
                "mtu".into(),
                m.to_string(),
            ],
            false,
        ));
    }
    steps.push((
        vec![
            "ip".into(),
            "link".into(),
            "set".into(),
            tc::IFB_DEV.into(),
            "up".into(),
        ],
        true,
    ));
    steps.push((
        vec![
            "qdisc".into(),
            "del".into(),
            "dev".into(),
            iface.into(),
            "ingress".into(),
        ],
        false,
    ));
    steps.push((
        vec![
            "qdisc".into(),
            "add".into(),
            "dev".into(),
            iface.into(),
            "handle".into(),
            "ffff:".into(),
            "ingress".into(),
        ],
        true,
    ));
    steps.push((
        vec![
            "filter".into(),
            "add".into(),
            "dev".into(),
            iface.into(),
            "parent".into(),
            "ffff:".into(),
            "protocol".into(),
            "all".into(),
            "u32".into(),
            "match".into(),
            "u32".into(),
            "0".into(),
            "0".into(),
            "action".into(),
            "mirred".into(),
            "egress".into(),
            "redirect".into(),
            "dev".into(),
            tc::IFB_DEV.into(),
        ],
        true,
    ));
    steps.push((root_qdisc_args(tc::IFB_DEV, netem_args), true));
    steps
}

fn read_mtu(iface: &str) -> Option<u32> {
    fs::read_to_string(format!("/sys/class/net/{}/mtu", iface))
        .ok()?
        .trim()
        .parse()
        .ok()
}

fn teardown_ifb_quiet(iface: &str) {
    for step in [
        vec!["qdisc", "del", "dev", iface, "ingress"],
        vec!["qdisc", "del", "dev", tc::IFB_DEV, "root"],
        vec!["ip", "link", "del", tc::IFB_DEV],
    ] {
        let _ = tc::run_tc(&step);
    }
}

impl Command {
    pub fn build_tc_args(&self) -> Result<Vec<String>, AppError> {
        match self {
            Command::Start { iface, params } => {
                validate_start(iface, params)?;
                let use_out = side_has_groups(params, Side::Out);
                let side = if use_out { Side::Out } else { Side::In };
                let netem_args =
                    tc::build_netem_args(&side_params(params, side)).map_err(AppError::Netem)?;
                let dev = if use_out { iface.as_str() } else { tc::IFB_DEV };
                Ok(root_qdisc_args(dev, &netem_args))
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
        match self {
            Command::Start { iface, params } => {
                validate_start(&iface, &params)?;
                let use_out = side_has_groups(&params, Side::Out);
                let use_in = iface != "lo" && side_has_groups(&params, Side::In);
                let egress_netem = if use_out {
                    Some(
                        tc::build_netem_args(&side_params(&params, Side::Out))
                            .map_err(AppError::Netem)?,
                    )
                } else {
                    None
                };
                let ingress_netem = if use_in {
                    Some(
                        tc::build_netem_args(&side_params(&params, Side::In))
                            .map_err(AppError::Netem)?,
                    )
                } else {
                    None
                };
                let root_args = egress_netem.as_ref().map(|a| root_qdisc_args(&iface, a));
                let bwifb_args = ingress_netem
                    .as_ref()
                    .map(|a| root_qdisc_args(tc::IFB_DEV, a));

                if let Some(netem_args) = &ingress_netem {
                    for (args, fatal) in ifb_setup_steps(&iface, netem_args, read_mtu(&iface)) {
                        let slice: Vec<&str> = args.iter().map(String::as_str).collect();
                        tracing::info!(args = ?slice, "executing");
                        if let Err(e) = tc::run_tc(&slice) {
                            if fatal {
                                tracing::warn!(error = %e, "ifb setup failed, rolling back");
                                teardown_ifb_quiet(&iface);
                                return Err(AppError::Tc(e));
                            }
                            if tc::is_not_found(&e) {
                                tracing::debug!(error = %e, "ifb setup step: target already absent");
                            } else {
                                tracing::warn!(error = %e, "ifb setup step failed (tolerated)");
                            }
                        }
                    }
                }

                if let Some(args) = &root_args {
                    let slice: Vec<&str> = args.iter().map(String::as_str).collect();
                    tracing::info!(args = ?slice, "executing tc");
                    if let Err(e) = tc::run_tc(&slice) {
                        if ingress_netem.is_some() {
                            teardown_ifb_quiet(&iface);
                        }
                        return Err(AppError::Tc(e));
                    }
                }

                state.set_active(true);
                state.set_selected_iface(&iface);
                state.set_active_egress(root_args.is_some());
                state.set_active_ingress(bwifb_args.is_some());
                state.remember_active_iface(&iface, bwifb_args.is_some());
                let description = params.describe(&|k| state.t(k));
                state.set_current_config(&description);
                let main_args = root_args.or(bwifb_args).unwrap_or_default();
                state.set_current_command(&format!("tc {}", main_args.join(" ")));
                Ok(Outcome::Started { description })
            }
            Command::Stop { iface } => {
                if !config::is_valid_iface_name(&iface) {
                    return Err(AppError::InvalidIface(iface));
                }
                state.cancel_autostop_timer();
                let mut ingress_left = false;
                if state.active_ingress() {
                    let ingress_gone = match tc::run_tc(&["qdisc", "del", "dev", &iface, "ingress"])
                    {
                        Ok(_) => true,
                        Err(e) if tc::is_not_found(&e) => {
                            tracing::debug!("ingress qdisc already absent, finishing cleanup");
                            true
                        }
                        Err(e) => {
                            tracing::warn!(
                                error = %e,
                                "failed to remove ingress qdisc; bwifb0 kept, marker retained"
                            );
                            false
                        }
                    };
                    ingress_left = !ingress_gone;
                    if ingress_gone {
                        let _ = tc::run_tc(&["qdisc", "del", "dev", tc::IFB_DEV, "root"]);
                        let _ = tc::run_tc(&["ip", "link", "del", tc::IFB_DEV]);
                        state.set_active_ingress(false);
                    }
                }
                if state.active_egress() {
                    let del_root: Vec<&str> = vec!["qdisc", "del", "dev", iface.as_str(), "root"];
                    tracing::info!(args = ?del_root, "executing tc");
                    tc::run_tc(&del_root)?;
                    state.set_active_egress(false);
                }

                state.set_active(false);
                state.set_active_egress(false);
                state.set_active_ingress(false);
                if !ingress_left {
                    state.forget_active_iface();
                }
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
    use crate::parameter_entries::Dir;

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

    #[test]
    fn start_requires_at_least_one_direction() {
        let mut p = ParsedParams {
            delay: "50".into(),
            ..Default::default()
        };
        p.dir_delay = Dir::None;
        p.dir_loss = Dir::None;
        p.dir_reorder = Dir::None;
        p.dir_corrupt = Dir::None;
        p.dir_duplicate = Dir::None;
        p.dir_limit = Dir::None;
        p.dir_rate = Dir::None;
        let cmd = Command::Start {
            iface: "eth0".into(),
            params: Box::new(p),
        };
        assert!(matches!(cmd.build_tc_args(), Err(AppError::NoDirection)));
    }

    #[test]
    fn ingress_only_shows_bwifb0_command() {
        let mut p = ParsedParams {
            delay: "50".into(),
            ..Default::default()
        };
        p.dir_delay = Dir::In;
        p.dir_loss = Dir::In;
        p.dir_reorder = Dir::In;
        p.dir_corrupt = Dir::In;
        p.dir_duplicate = Dir::In;
        p.dir_limit = Dir::In;
        p.dir_rate = Dir::In;
        let cmd = Command::Start {
            iface: "eth0".into(),
            params: Box::new(p),
        };
        let args = cmd.build_tc_args().unwrap();
        assert_eq!(
            str_refs(&args),
            vec![
                "qdisc", "replace", "dev", "bwifb0", "root", "handle", "bad0:", "netem", "delay",
                "50ms"
            ]
        );
    }

    #[test]
    fn lo_requires_egress_direction() {
        let mut p = ParsedParams {
            delay: "50".into(),
            ..Default::default()
        };
        p.dir_delay = Dir::In;
        p.dir_loss = Dir::In;
        p.dir_reorder = Dir::In;
        p.dir_corrupt = Dir::In;
        p.dir_duplicate = Dir::In;
        p.dir_limit = Dir::In;
        p.dir_rate = Dir::In;
        let cmd = Command::Start {
            iface: "lo".into(),
            params: Box::new(p),
        };
        assert!(matches!(cmd.build_tc_args(), Err(AppError::NoDirection)));
    }

    #[test]
    fn build_tc_args_respects_dir_split() {
        let mut p = ParsedParams {
            delay: "50".into(),
            loss: Some("5".into()),
            ..Default::default()
        };
        p.dir_loss = Dir::In;
        let cmd = Command::Start {
            iface: "eth0".into(),
            params: Box::new(p),
        };
        let args = cmd.build_tc_args().unwrap();
        assert_eq!(
            str_refs(&args),
            vec![
                "qdisc", "replace", "dev", "eth0", "root", "handle", "bad0:", "netem", "delay",
                "50ms"
            ]
        );
    }

    #[test]
    fn ifb_setup_steps_sequence() {
        let netem = vec!["delay".to_string(), "50ms".to_string()];
        let steps = ifb_setup_steps("eth0", &netem, Some(1500));
        let args: Vec<Vec<String>> = steps.iter().map(|(a, _)| a.clone()).collect();
        assert_eq!(args[0], vec!["modprobe".to_string(), "ifb".to_string()]);
        assert!(args.contains(&vec![
            "qdisc".to_string(),
            "add".to_string(),
            "dev".to_string(),
            "eth0".to_string(),
            "handle".to_string(),
            "ffff:".to_string(),
            "ingress".to_string(),
        ]));
        assert!(args
            .iter()
            .any(|a| a.len() == 19 && a[0] == "filter" && a[18] == tc::IFB_DEV));
        assert!(args.contains(&root_qdisc_args(tc::IFB_DEV, &netem)));
        assert!(args
            .iter()
            .any(|a| a.len() == 6 && a[4] == "mtu" && a[5] == "1500"));
        let bwifb_len = 8 + netem.len();
        let bwifb_pos = args
            .iter()
            .position(|a| {
                a.len() == bwifb_len && a[0] == "qdisc" && a[1] == "replace" && a[3] == tc::IFB_DEV
            })
            .expect("bwifb0 netem replace step");
        assert!(steps[bwifb_pos].1, "bwifb0 netem replace must be fatal");
    }

    #[test]
    fn ifb_setup_steps_without_mtu() {
        let netem = vec!["delay".to_string()];
        let steps = ifb_setup_steps("eth0", &netem, None);
        assert!(!steps.iter().any(|(a, _)| a.iter().any(|x| x == "mtu")));
    }
}
