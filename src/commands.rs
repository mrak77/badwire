use crate::config;
use crate::error::AppError;
use crate::parameter_entries::{side_has_groups, side_params, ParsedParams, Side};
use crate::state::{AppState, RecoveryMarker};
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
    Started,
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
/// Существующие owned-ресурсы переиспользуются: Setup не удаляет их заранее.
fn ifb_setup_steps(
    iface: &str,
    netem_args: &[String],
    mtu: Option<u32>,
    create_ifb: bool,
    create_ingress: bool,
) -> Vec<Step> {
    let mut steps: Vec<Step> = vec![(vec!["modprobe".into(), "ifb".into()], false)];
    if create_ifb {
        steps.push((
            vec![
                "ip".into(),
                "link".into(),
                "add".into(),
                tc::IFB_DEV.into(),
                "type".into(),
                "ifb".into(),
            ],
            true,
        ));
    }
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
    if create_ingress {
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
    }
    steps.push((root_qdisc_args(tc::IFB_DEV, netem_args), true));
    steps
}

fn is_ifb_link_add(args: &[String]) -> bool {
    args.len() == 6
        && args[0] == "ip"
        && args[1] == "link"
        && args[2] == "add"
        && args[3] == tc::IFB_DEV
}

fn is_ingress_qdisc_add(args: &[String]) -> bool {
    args.len() == 7
        && args[0] == "qdisc"
        && args[1] == "add"
        && args[5] == "ffff:"
        && args[6] == "ingress"
}

/// Remove only resources created by this invocation. Resources that existed
/// before Start are deliberately left untouched on a failed setup. Partial
/// states are removed only after the exact ownership checks in tc::rollback_created.
fn rollback_created_ifb(iface: &str, ifb_created: bool, ingress_created: bool) {
    if let Err(e) = tc::rollback_created(iface, ifb_created, ingress_created) {
        tracing::warn!(error = %e, "could not safely roll back all created resources");
    }
}

fn read_mtu(iface: &str) -> Option<u32> {
    fs::read_to_string(format!("/sys/class/net/{}/mtu", iface))
        .ok()?
        .trim()
        .parse()
        .ok()
}

impl Command {
    pub fn execute(self, state: &AppState) -> Result<Outcome, AppError> {
        self.execute_with_root_replace(state, None)
    }

    /// `confirmed_root` pins the canonical fingerprint of the complete foreign
    /// qdisc tree observed by the caller before Start. Default qdiscs need no
    /// confirmation; changed or unpinned foreign qdiscs are rejected.
    pub fn execute_with_root_replace(
        self,
        state: &AppState,
        confirmed_root: Option<String>,
    ) -> Result<Outcome, AppError> {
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

                let safety = tc::check_start(&iface, use_out, use_in).map_err(AppError::Tc)?;
                if let Some(foreign) = safety.root_qdisc.confirmation() {
                    if confirmed_root.as_deref() != Some(foreign.fingerprint.as_str()) {
                        return Err(AppError::Tc(tc::TcError::UnsafeState(format!(
                            "root qdisc {} requires confirmation",
                            foreign.description
                        ))));
                    }
                }
                let initial_root_fingerprint = match &safety.root_qdisc {
                    tc::RootQdiscStatus::Ours(qdisc) => Some(qdisc.fingerprint.clone()),
                    _ => None,
                };

                let ifb_absent = matches!(&safety.ifb, tc::IfbStatus::Absent);
                let ingress_absent = matches!(&safety.ingress, tc::IngressQdiscStatus::Absent);
                let recovery_egress = root_args.is_some();
                let recovery_ingress = bwifb_args.is_some();
                state.write_recovery_marker(RecoveryMarker {
                    iface: iface.clone(),
                    egress: recovery_egress,
                    ingress: recovery_ingress,
                    setup: true,
                    ifb_absent,
                    ingress_absent,
                    root_fingerprint: initial_root_fingerprint,
                })?;

                let mut ifb_created = false;
                let mut ingress_created = false;
                if let Some(netem_args) = &ingress_netem {
                    let create_ifb = ifb_absent;
                    let create_ingress = ingress_absent;
                    for (args, fatal) in ifb_setup_steps(
                        &iface,
                        netem_args,
                        read_mtu(&iface),
                        create_ifb,
                        create_ingress,
                    ) {
                        let slice: Vec<&str> = args.iter().map(String::as_str).collect();
                        tracing::info!(args = ?slice, "executing");
                        match tc::run_tc(&slice) {
                            Ok(_) => {
                                if is_ifb_link_add(&args) {
                                    ifb_created = true;
                                }
                                if is_ingress_qdisc_add(&args) {
                                    ingress_created = true;
                                }
                            }
                            Err(e) if fatal => {
                                tracing::warn!(error = %e, "ifb setup failed, rolling back");
                                rollback_created_ifb(&iface, ifb_created, ingress_created);
                                return Err(AppError::Tc(e));
                            }
                            Err(e) => {
                                if tc::is_not_found(&e) {
                                    tracing::debug!(error = %e, "ifb setup step: target already absent");
                                } else {
                                    tracing::warn!(error = %e, "ifb setup step failed (tolerated)");
                                }
                            }
                        }
                    }
                }

                if let Some(args) = &root_args {
                    match tc::root_qdisc_status(&iface) {
                        Ok(status) => {
                            if let Some(foreign) = status.confirmation() {
                                if confirmed_root.as_deref() != Some(foreign.fingerprint.as_str()) {
                                    rollback_created_ifb(&iface, ifb_created, ingress_created);
                                    return Err(AppError::Tc(tc::TcError::UnsafeState(format!(
                                        "root qdisc {} requires confirmation",
                                        foreign.description
                                    ))));
                                }
                            }
                        }
                        Err(e) => {
                            rollback_created_ifb(&iface, ifb_created, ingress_created);
                            return Err(AppError::Tc(e));
                        }
                    }
                    let slice: Vec<&str> = args.iter().map(String::as_str).collect();
                    tracing::info!(args = ?slice, "executing tc");
                    if let Err(e) = tc::run_tc(&slice) {
                        rollback_created_ifb(&iface, ifb_created, ingress_created);
                        return Err(AppError::Tc(e));
                    }
                }

                // A successful replace is not itself proof of ownership. Read
                // the resulting tree and pin its fingerprint for Stop/recovery.
                let root_fingerprint = if recovery_egress {
                    match tc::root_qdisc_status(&iface) {
                        Ok(tc::RootQdiscStatus::Ours(qdisc)) => Some(qdisc.fingerprint),
                        Ok(_) => {
                            rollback_created_ifb(&iface, ifb_created, ingress_created);
                            return Err(AppError::Tc(tc::TcError::UnsafeState(
                                "root qdisc is not owned after replacement".into(),
                            )));
                        }
                        Err(e) => {
                            rollback_created_ifb(&iface, ifb_created, ingress_created);
                            return Err(AppError::Tc(e));
                        }
                    }
                } else {
                    None
                };

                if let Err(e) = state.write_recovery_marker(RecoveryMarker {
                    iface: iface.clone(),
                    egress: recovery_egress,
                    ingress: recovery_ingress,
                    setup: false,
                    ifb_absent,
                    ingress_absent,
                    root_fingerprint: root_fingerprint.clone(),
                }) {
                    tracing::warn!(error = %e, "could not mark recovery setup complete");
                }

                state.set_active(true);
                state.set_active_root_fingerprint(root_fingerprint);
                state.set_selected_iface(&iface);
                state.set_active_egress(recovery_egress);
                state.set_active_ingress(recovery_ingress);
                let description = params.describe(&|k| state.t(k));
                state.set_current_config(&description);
                Ok(Outcome::Started)
            }
            Command::Stop { iface } => {
                if !config::is_valid_iface_name(&iface) {
                    return Err(AppError::InvalidIface(iface));
                }
                state.cancel_autostop_timer();
                if state.active_ingress() {
                    tc::delete_our_ingress(&iface).map_err(AppError::Tc)?;
                    tc::delete_our_ifb().map_err(AppError::Tc)?;
                    state.set_active_ingress(false);
                }
                if state.active_egress() {
                    let root_fingerprint = state.active_root_fingerprint();
                    tc::delete_our_root(&iface, root_fingerprint.as_deref())
                        .map_err(AppError::Tc)?;
                    state.set_active_egress(false);
                }

                state.set_active(false);
                state.set_active_egress(false);
                state.set_active_ingress(false);
                if let Err(e) = state.forget_active_iface() {
                    tracing::warn!(error = %e, "could not remove recovery marker");
                }
                state.set_current_config(&state.t("status.no_config"));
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

/// The full command sequence Start will execute: IFB setup for incoming
/// traffic first (shown as a from-scratch setup; resources BadWire already
/// owns are reused at runtime and their steps are skipped), then the main
/// netem command for outgoing traffic. Used by the UI preview.
pub fn build_preview_sequence(
    iface: &str,
    params: &ParsedParams,
) -> Result<Vec<Vec<String>>, AppError> {
    validate_start(iface, params)?;
    let use_out = side_has_groups(params, Side::Out);
    let use_in = iface != "lo" && side_has_groups(params, Side::In);
    let mut sequence: Vec<Vec<String>> = Vec::new();
    if use_in {
        let netem_args =
            tc::build_netem_args(&side_params(params, Side::In)).map_err(AppError::Netem)?;
        for (args, _fatal) in ifb_setup_steps(iface, &netem_args, read_mtu(iface), true, true) {
            sequence.push(args);
        }
    }
    if use_out {
        let netem_args =
            tc::build_netem_args(&side_params(params, Side::Out)).map_err(AppError::Netem)?;
        sequence.push(root_qdisc_args(iface, &netem_args));
    }
    Ok(sequence)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parameter_entries::Dir;
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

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
    fn preview_sequence_out_only_is_single_root_command() {
        let sequence = build_preview_sequence("eth0", &lifecycle_params()).unwrap();
        assert_eq!(sequence.len(), 1);
        assert_eq!(
            str_refs(&sequence[0]),
            vec![
                "qdisc", "replace", "dev", "eth0", "root", "handle", "bad0:", "netem", "delay",
                "50ms"
            ]
        );
    }

    #[test]
    fn preview_sequence_in_includes_ifb_setup() {
        let mut params = lifecycle_params();
        params.dir_delay = Dir::In;
        let sequence = build_preview_sequence("eth0", &params).unwrap();
        assert_eq!(
            sequence.first().unwrap(),
            &vec!["modprobe".to_string(), "ifb".to_string()]
        );
        assert!(sequence.iter().any(|a| is_ingress_qdisc_add(a)));
        assert!(sequence
            .iter()
            .any(|a| a.first().map(String::as_str) == Some("filter")));
        // The sequence ends with the netem root on bwifb0 and never replaces
        // the root qdisc on the physical interface.
        let last = sequence.last().unwrap();
        assert_eq!(last[0], "qdisc");
        assert_eq!(last[1], "replace");
        assert_eq!(last[3], tc::IFB_DEV);
        assert!(!sequence.iter().any(|a| {
            a[0] == "qdisc" && a[1] == "replace" && a.get(3).map(String::as_str) == Some("eth0")
        }));
    }

    #[test]
    fn preview_sequence_both_sides_orders_ifb_before_root() {
        let mut params = lifecycle_params();
        params.dir_delay = Dir::Both;
        let sequence = build_preview_sequence("eth0", &params).unwrap();
        assert_eq!(sequence.first().unwrap()[0], "modprobe");
        let bwifb_pos = sequence
            .iter()
            .position(|a| a[0] == "qdisc" && a.get(3).map(String::as_str) == Some(tc::IFB_DEV))
            .expect("bwifb0 netem step");
        let eth_pos = sequence
            .iter()
            .position(|a| {
                a[0] == "qdisc" && a[1] == "replace" && a.get(3).map(String::as_str) == Some("eth0")
            })
            .expect("eth0 root step");
        assert!(
            bwifb_pos < eth_pos,
            "IFB setup must precede the root command"
        );
    }

    #[test]
    fn rejects_invalid_iface() {
        let params = ParsedParams {
            delay: "50".into(),
            ..Default::default()
        };
        for iface in ["", "-h", "bwifb0", "eth 0", "a".repeat(16).as_str()] {
            assert!(
                matches!(
                    build_preview_sequence(iface, &params),
                    Err(AppError::InvalidIface(_))
                ),
                "iface {iface:?} must be rejected"
            );
        }
    }

    #[test]
    fn stop_rejects_invalid_iface() {
        let state = AppState::new_for_test();
        for iface in ["-h", "bwifb0"] {
            let result = Command::Stop {
                iface: iface.into(),
            }
            .execute(&state);
            assert!(
                matches!(result, Err(AppError::InvalidIface(_))),
                "iface {iface:?} must be rejected"
            );
        }
    }

    #[test]
    fn distribution_without_jitter_rejected() {
        let p = ParsedParams {
            delay: "100".into(),
            distribution: Some("normal".into()),
            ..Default::default()
        };
        assert!(matches!(
            build_preview_sequence("eth0", &p),
            Err(AppError::DistributionNeedsJitter)
        ));
    }

    #[test]
    fn netem_params_appended_after_netem_keyword() {
        let mut p = lifecycle_params();
        p.jitter = Some("5".into());
        p.loss = Some("1".into());
        p.rate_value = Some("2".into());
        p.rate_unit = Some("mbit".into());
        let sequence = build_preview_sequence("eth0", &p).unwrap();
        assert_eq!(sequence.len(), 1);
        assert_eq!(
            str_refs(&sequence[0]),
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
        assert!(matches!(
            build_preview_sequence("eth0", &p),
            Err(AppError::NoDirection)
        ));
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
        assert!(matches!(
            build_preview_sequence("lo", &p),
            Err(AppError::NoDirection)
        ));
    }

    #[test]
    fn preview_sequence_respects_dir_split() {
        let mut p = lifecycle_params();
        p.loss = Some("5".into());
        p.dir_loss = Dir::In;
        let sequence = build_preview_sequence("eth0", &p).unwrap();
        // The outgoing command carries only the outgoing delay group...
        let root = sequence
            .iter()
            .find(|a| {
                a[0] == "qdisc" && a[1] == "replace" && a.get(3).map(String::as_str) == Some("eth0")
            })
            .expect("eth0 root command");
        assert_eq!(
            str_refs(root),
            vec![
                "qdisc", "replace", "dev", "eth0", "root", "handle", "bad0:", "netem", "delay",
                "50ms"
            ]
        );
        // ...while the incoming-only loss lands on the bwifb0 command.
        let bwifb = sequence
            .iter()
            .find(|a| a[0] == "qdisc" && a.get(3).map(String::as_str) == Some(tc::IFB_DEV))
            .expect("bwifb0 command");
        assert!(str_refs(bwifb).contains(&"loss"));
    }

    #[test]
    fn ifb_setup_steps_sequence() {
        let netem = vec!["delay".to_string(), "50ms".to_string()];
        let steps = ifb_setup_steps("eth0", &netem, Some(1500), true, true);
        let args: Vec<Vec<String>> = steps.iter().map(|(a, _)| a.clone()).collect();
        assert_eq!(args[0], vec!["modprobe".to_string(), "ifb".to_string()]);
        assert!(!args.iter().any(|a| a.iter().any(|x| x == "del")));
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
        let steps = ifb_setup_steps("eth0", &netem, None, true, true);
        assert!(!steps.iter().any(|(a, _)| a.iter().any(|x| x == "mtu")));
    }

    #[test]
    fn ifb_setup_reuses_owned_resources_without_deleting_them() {
        let netem = vec!["delay".to_string(), "50ms".to_string()];
        let steps = ifb_setup_steps("eth0", &netem, None, false, false);
        assert!(!steps.iter().any(|(args, _)| is_ifb_link_add(args)));
        assert!(!steps.iter().any(|(args, _)| is_ingress_qdisc_add(args)));
        assert!(!steps
            .iter()
            .any(|(args, _)| args.first().map(String::as_str) == Some("filter")));
        assert!(steps
            .iter()
            .any(|(args, _)| args == &root_qdisc_args(tc::IFB_DEV, &netem)));
    }

    const DEFAULT_ROOT: &str = r#"[{"kind":"noqueue","handle":"0:","root":true,"options":{}}]"#;
    const OUR_ROOT: &str = r#"[{"kind":"netem","handle":"bad0:","root":true}]"#;
    const FOREIGN_ROOT: &str = r#"[{"kind":"htb","handle":"1:","root":true}]"#;
    const OUR_FILTER_JSON: &str = r#"[{"protocol":"all","pref":49152,"kind":"u32","chain":0,"options":{"fh":"800::800","match":{"value":"0","mask":"0","offmask":"","off":0},"actions":[{"kind":"mirred","mirred_action":"redirect","direction":"egress","to_dev":"bwifb0"}]}}]"#;

    struct MockTc {
        root: RefCell<String>,
        calls: RefCell<Vec<String>>,
        fail_root_replace: Cell<bool>,
        ifb_exists: Cell<bool>,
        ingress_exists: Cell<bool>,
        ifb_root_ours: Cell<bool>,
        ingress_filters: RefCell<Option<String>>,
    }

    impl MockTc {
        fn new(root: &str) -> Self {
            Self {
                root: RefCell::new(root.into()),
                calls: RefCell::new(Vec::new()),
                fail_root_replace: Cell::new(false),
                ifb_exists: Cell::new(false),
                ingress_exists: Cell::new(false),
                ifb_root_ours: Cell::new(false),
                ingress_filters: RefCell::new(None),
            }
        }

        fn calls(&self) -> Vec<String> {
            self.calls.borrow().clone()
        }

        fn eth0_json(&self) -> String {
            let root = self.root.borrow().clone();
            let mut value: serde_json::Value = serde_json::from_str(&root).unwrap();
            if self.ingress_exists.get() {
                value.as_array_mut().unwrap().push(serde_json::json!({
                    "kind": "ingress", "handle": "ffff:", "parent": "ffff:"
                }));
            }
            serde_json::to_string(&value).unwrap()
        }
    }

    impl tc::TcRunner for MockTc {
        fn run(&self, args: &[&str]) -> Result<String, tc::TcError> {
            self.calls
                .borrow_mut()
                .push(format!("run: {}", args.join(" ")));
            let dev_is_main = args.get(3).is_some_and(|dev| *dev != tc::IFB_DEV);
            let is_root_replace = args.first() == Some(&"qdisc")
                && args.get(1) == Some(&"replace")
                && dev_is_main
                && args.get(4) == Some(&"root");
            let is_ifb_root_replace = args.first() == Some(&"qdisc")
                && args.get(1) == Some(&"replace")
                && args.get(3) == Some(&tc::IFB_DEV)
                && args.get(4) == Some(&"root");
            let is_root_delete = args.first() == Some(&"qdisc")
                && args.get(1) == Some(&"del")
                && dev_is_main
                && args.get(4) == Some(&"root");
            let is_ingress_add = args.len() == 7
                && args[0] == "qdisc"
                && args[1] == "add"
                && dev_is_main
                && args[5] == "ffff:"
                && args[6] == "ingress";
            let is_ingress_delete = args.len() == 5
                && args[0] == "qdisc"
                && args[1] == "del"
                && dev_is_main
                && args[4] == "ingress";
            let is_ifb_link_add =
                args.len() >= 3 && args[0] == "ip" && args[1] == "link" && args[2] == "add";
            let is_ifb_link_delete = args.len() == 4
                && args[0] == "ip"
                && args[1] == "link"
                && args[2] == "del"
                && args[3] == tc::IFB_DEV;
            let is_ifb_link_set = args.len() >= 4
                && args[0] == "ip"
                && args[1] == "link"
                && args[2] == "set"
                && args[3] == tc::IFB_DEV;
            let is_filter_add = args.first() == Some(&"filter") && args.get(1) == Some(&"add");
            let is_modprobe = args.first() == Some(&"modprobe");

            if is_root_replace {
                if self.fail_root_replace.get() {
                    return Err(tc::TcError::Command(1, "injected failure".into()));
                }
                *self.root.borrow_mut() = OUR_ROOT.into();
                return Ok(String::new());
            }
            if is_ifb_root_replace {
                self.ifb_root_ours.set(true);
                return Ok(String::new());
            }
            if is_ingress_add {
                self.ingress_exists.set(true);
                return Ok(String::new());
            }
            if is_ingress_delete {
                self.ingress_exists.set(false);
                return Ok(String::new());
            }
            if is_ifb_link_add {
                self.ifb_exists.set(true);
                return Ok(String::new());
            }
            if is_ifb_link_delete {
                self.ifb_exists.set(false);
                self.ifb_root_ours.set(false);
                return Ok(String::new());
            }
            if is_ifb_link_set || is_filter_add || is_modprobe {
                return Ok(String::new());
            }
            if is_root_delete {
                *self.root.borrow_mut() = DEFAULT_ROOT.into();
                return Ok(String::new());
            }
            Err(tc::TcError::UnsafeState(format!(
                "unexpected command in lifecycle test: {}",
                args.join(" ")
            )))
        }

        fn run_readonly(&self, args: &[&str]) -> Result<String, tc::TcError> {
            self.calls
                .borrow_mut()
                .push(format!("read: {}", args.join(" ")));
            if args.len() == 7
                && args[0] == "ip"
                && args[1] == "-details"
                && args[2] == "-j"
                && args[3] == "link"
                && args[4] == "show"
                && args[5] == "dev"
                && args[6] == tc::IFB_DEV
            {
                if !self.ifb_exists.get() {
                    return Err(tc::TcError::Command(
                        2,
                        "Cannot find device \"bwifb0\"".into(),
                    ));
                }
                return Ok(
                    r#"[{"ifname":"bwifb0","link_type":"ifb","linkinfo":{"info_kind":"ifb"}}]"#
                        .into(),
                );
            }
            if args.len() == 5
                && args[0] == "-j"
                && args[1] == "qdisc"
                && args[2] == "show"
                && args[3] == "dev"
            {
                if args[4] == tc::IFB_DEV {
                    return Ok(if self.ifb_root_ours.get() {
                        OUR_ROOT.into()
                    } else {
                        "[]".into()
                    });
                }
                return Ok(self.eth0_json());
            }
            if args.len() >= 5 && args[0] == "-j" && args[1] == "filter" && args[2] == "show" {
                let dev = args.get(4).copied().unwrap_or("");
                if dev != tc::IFB_DEV && self.ingress_exists.get() {
                    return Ok(self
                        .ingress_filters
                        .borrow()
                        .clone()
                        .unwrap_or_else(|| OUR_FILTER_JSON.to_string()));
                }
                return Ok("[]".into());
            }
            Err(tc::TcError::UnsafeState(format!(
                "unexpected read in lifecycle test: {}",
                args.join(" ")
            )))
        }
    }

    fn lifecycle_context(root: &str) -> (Rc<MockTc>, tempfile::TempDir, AppState) {
        let directory = tempfile::tempdir().unwrap();
        crate::state::set_test_last_iface_path(directory.path().join("last_iface"));
        let state = AppState::new_for_test();
        let runner = Rc::new(MockTc::new(root));
        tc::set_test_runner(runner.clone());
        (runner, directory, state)
    }

    fn clean_lifecycle_context() {
        tc::clear_test_runner();
        crate::state::clear_test_last_iface_path();
    }

    fn lifecycle_params() -> ParsedParams {
        let mut params = ParsedParams {
            delay: "50".into(),
            ..Default::default()
        };
        params.dir_delay = Dir::Out;
        params.dir_loss = Dir::Out;
        params.dir_reorder = Dir::Out;
        params.dir_corrupt = Dir::Out;
        params.dir_duplicate = Dir::Out;
        params.dir_limit = Dir::Out;
        params.dir_rate = Dir::Out;
        params
    }

    #[test]
    fn start_and_stop_lifecycle_uses_only_owned_qdisc() {
        let (runner, directory, state) = lifecycle_context(DEFAULT_ROOT);
        let marker = directory.path().join("last_iface");
        start_cmd("eth0", lifecycle_params())
            .execute(&state)
            .unwrap();
        assert!(state.is_active());
        assert!(state.active_egress());
        assert!(marker.exists());
        assert!(runner
            .calls()
            .iter()
            .any(|call| call.contains("qdisc replace dev eth0 root")));

        stop_netem(&state, "eth0").unwrap();
        assert!(!state.is_active());
        assert!(!state.active_egress());
        assert!(!marker.exists());
        assert!(runner
            .calls()
            .iter()
            .any(|call| call.contains("qdisc del dev eth0 root")));
        clean_lifecycle_context();
    }

    #[test]
    fn failed_start_preserves_recovery_marker_and_does_not_report_active() {
        let (runner, directory, state) = lifecycle_context(DEFAULT_ROOT);
        let marker = directory.path().join("last_iface");
        runner.fail_root_replace.set(true);
        let result = start_cmd("eth0", lifecycle_params()).execute(&state);
        assert!(result.is_err());
        assert!(!state.is_active());
        assert!(
            marker.exists(),
            "recovery marker must survive a failed setup"
        );
        assert!(!runner
            .calls()
            .iter()
            .any(|call| call.contains("qdisc del dev eth0 root")));
        clean_lifecycle_context();
    }

    #[test]
    fn failed_bidirectional_start_rolls_back_only_created_ifb_resources() {
        let (runner, directory, state) = lifecycle_context(DEFAULT_ROOT);
        let marker = directory.path().join("last_iface");
        runner.fail_root_replace.set(true);
        let mut params = lifecycle_params();
        params.dir_delay = Dir::Both;
        let result = start_cmd("eth0", params).execute(&state);
        assert!(result.is_err());
        assert!(!state.is_active());
        assert!(marker.exists());
        let calls = runner.calls();
        assert!(calls
            .iter()
            .any(|call| call.contains("qdisc del dev eth0 ingress")));
        assert!(calls.iter().any(|call| call.contains("ip link del bwifb0")));
        clean_lifecycle_context();
    }

    #[test]
    fn changed_badwire_handle_root_requires_new_confirmation_and_cannot_be_deleted() {
        let changed =
            r#"[{"kind":"netem","handle":"bad0:","root":true,"options":{"delay":"100ms"}}]"#;
        let (runner, _directory, state) = lifecycle_context(changed);
        let result = start_cmd("eth0", lifecycle_params()).execute(&state);
        assert!(matches!(
            result,
            Err(AppError::Tc(tc::TcError::UnsafeState(_)))
        ));
        assert!(!runner
            .calls()
            .iter()
            .any(|call| call.contains("qdisc replace") || call.contains("qdisc del")));
        clean_lifecycle_context();

        let (runner, _directory, state) = lifecycle_context(DEFAULT_ROOT);
        start_cmd("eth0", lifecycle_params())
            .execute(&state)
            .unwrap();
        *runner.root.borrow_mut() = changed.into();
        let result = stop_netem(&state, "eth0");
        assert!(matches!(
            result,
            Err(AppError::Tc(tc::TcError::UnsafeState(_)))
        ));
        assert!(!runner
            .calls()
            .iter()
            .any(|call| call.contains("qdisc del dev eth0 root")));
        clean_lifecycle_context();
    }

    #[test]
    fn foreign_root_requires_matching_full_fingerprint_confirmation() {
        let (runner, _directory, state) = lifecycle_context(FOREIGN_ROOT);
        let result = start_cmd("eth0", lifecycle_params()).execute(&state);
        assert!(matches!(
            result,
            Err(AppError::Tc(tc::TcError::UnsafeState(_)))
        ));
        assert!(!runner
            .calls()
            .iter()
            .any(|call| call.contains("qdisc replace") || call.contains("qdisc del")));
        let stale = start_cmd("eth0", lifecycle_params())
            .execute_with_root_replace(&state, Some("stale-fingerprint".into()));
        assert!(stale.is_err());

        let safety = tc::check_start("eth0", true, false).unwrap();
        let fingerprint = match safety.root_qdisc {
            tc::RootQdiscStatus::Foreign(foreign) => foreign.fingerprint,
            other => panic!("expected foreign root, got {other:?}"),
        };
        start_cmd("eth0", lifecycle_params())
            .execute_with_root_replace(&state, Some(fingerprint))
            .unwrap();
        assert!(state.is_active());
        clean_lifecycle_context();
    }

    fn both_directions(mut p: ParsedParams) -> ParsedParams {
        p.dir_delay = Dir::Both;
        p
    }

    fn unpinned_marker(state: &AppState, iface: &str, egress: bool, ingress: bool, setup: bool) {
        state
            .write_recovery_marker(RecoveryMarker {
                iface: iface.into(),
                egress,
                ingress,
                setup,
                ifb_absent: true,
                ingress_absent: true,
                root_fingerprint: None,
            })
            .unwrap();
    }

    #[test]
    fn stop_removes_ingress_when_ifb_was_deleted_externally() {
        let (runner, _directory, state) = lifecycle_context(DEFAULT_ROOT);
        start_cmd("eth0", both_directions(lifecycle_params()))
            .execute(&state)
            .unwrap();
        assert!(state.is_active());
        assert!(state.active_ingress());
        runner.ifb_exists.set(false);
        stop_netem(&state, "eth0").unwrap();
        assert!(!state.is_active());
        assert!(!state.active_ingress());
        assert!(runner
            .calls()
            .iter()
            .any(|call| call.contains("qdisc del dev eth0 ingress")));
        clean_lifecycle_context();
    }

    #[test]
    fn start_reuses_stale_ingress_when_ifb_is_absent() {
        let (runner, _directory, state) = lifecycle_context(DEFAULT_ROOT);
        runner.ingress_exists.set(true);
        start_cmd("eth0", both_directions(lifecycle_params()))
            .execute(&state)
            .unwrap();
        assert!(state.is_active());
        let calls = runner.calls();
        assert!(!calls
            .iter()
            .any(|call| call.contains("qdisc add dev eth0 handle ffff:")));
        assert!(!calls.iter().any(|call| call.contains("filter add")));
        clean_lifecycle_context();
    }

    #[test]
    fn start_refuses_ingress_with_foreign_filters_when_ifb_absent() {
        let (runner, _directory, state) = lifecycle_context(DEFAULT_ROOT);
        runner.ingress_exists.set(true);
        runner.ingress_filters.replace(Some(
            r#"[{"protocol":"all","pref":100,"kind":"u32","chain":0}]"#.into(),
        ));
        let result = start_cmd("eth0", both_directions(lifecycle_params())).execute(&state);
        assert!(matches!(
            result,
            Err(AppError::Tc(tc::TcError::UnsafeState(_)))
        ));
        clean_lifecycle_context();
    }

    #[test]
    fn cleanup_accepts_unpinned_lone_netem_root() {
        let (runner, directory, state) = lifecycle_context(OUR_ROOT);
        unpinned_marker(&state, "lo", true, false, false);
        crate::state::cleanup_stale_qdisc();
        assert!(!directory.path().join("last_iface").exists());
        assert!(runner
            .calls()
            .iter()
            .any(|call| call.contains("qdisc del dev lo root")));
        clean_lifecycle_context();
    }

    #[test]
    fn cleanup_refuses_unpinned_foreign_root() {
        let (runner, directory, state) = lifecycle_context(FOREIGN_ROOT);
        unpinned_marker(&state, "lo", true, false, false);
        crate::state::cleanup_stale_qdisc();
        assert!(directory.path().join("last_iface").exists());
        assert!(!runner.calls().iter().any(|call| call.contains("qdisc del")));
        clean_lifecycle_context();
    }

    #[test]
    fn cleanup_removes_stale_ingress_when_ifb_was_deleted_externally() {
        let (runner, directory, state) = lifecycle_context(DEFAULT_ROOT);
        runner.ingress_exists.set(true);
        unpinned_marker(&state, "lo", false, true, true);
        crate::state::cleanup_stale_qdisc();
        assert!(!directory.path().join("last_iface").exists());
        assert!(runner
            .calls()
            .iter()
            .any(|call| call.contains("qdisc del dev lo ingress")));
        clean_lifecycle_context();
    }
}
