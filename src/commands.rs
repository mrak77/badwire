use crate::error::AppError;
use crate::parameter_entries::ParsedParams;
use crate::state::AppState;
use crate::tc;

pub fn start_netem(
    state: &AppState,
    net_interface: &str,
    params: &ParsedParams,
) -> Result<(), AppError> {
    let args = tc::build_netem_args(
        &params.delay,
        params.jitter.as_deref(),
                                    params.loss.as_deref(),
                                    params.loss_corr.as_deref(),
                                    params.reorder.as_deref(),
                                    params.reorder_corr.as_deref(),
                                    params.corrupt.as_deref(),
                                    params.corrupt_corr.as_deref(),
                                    params.duplicate.as_deref(),
                                    params.duplicate_corr.as_deref(),
    )
    .map_err(AppError::Validation)?;

    let mut full_args: Vec<String> = vec![
        "qdisc".into(),
        "replace".into(),
        "dev".into(),
        net_interface.into(),
        "root".into(),
        "handle".into(),
        format!("{}:", tc::BADWIRE_HANDLE),
            "netem".into(),
    ];
    full_args.extend(args);

    let slice: Vec<&str> = full_args.iter().map(|s| s.as_str()).collect();
    tc::run_tc(&slice)?;

    state.set_active(true);
    state.set_selected_iface(net_interface);
    state.remember_active_iface(net_interface);
    let desc = params.describe(&|k| state.t(k));
    state.set_current_config(&desc);
    Ok(())
}

pub fn stop_netem(state: &AppState, iface: &str) -> Result<(), AppError> {
    let args = ["qdisc", "del", "dev", iface, "root"];
    tc::run_tc(&args)?;
    state.set_active(false);
    state.forget_active_iface();
    state.set_current_config(&state.t("status.no_config"));
    Ok(())
}
