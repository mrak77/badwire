use crate::config;
use crate::helpers;
use crate::i18n::Translator;
use crate::parameter_entries::ParsedParams;
use serde::{Deserialize, Serialize};
#[cfg(test)]
use std::cell::RefCell;
use std::path::PathBuf;
use std::process::Command;
#[cfg(test)]
use std::rc::Rc;
use thiserror::Error;

pub const BADWIRE_HANDLE: &str = "bad0";
pub const IFB_DEV: &str = "bwifb0";

#[derive(Error, Debug)]
pub enum TcError {
    #[error("Failed to execute tc: {0}")]
    Io(#[from] std::io::Error),
    #[error("tc command failed with exit code {0}: {1}")]
    Command(i32, String),
    #[error("Root privileges required. Please authenticate.")]
    AuthRequired,
    #[error("unsafe tc state: {0}")]
    UnsafeState(String),
}

impl TcError {
    pub fn message(&self, tr: &Translator) -> String {
        match self {
            TcError::Io(e) => tr.t_with("tc.error.io", &[("error", &e.to_string())]),
            TcError::Command(code, stderr) => tr.t_with(
                "tc.error.command",
                &[("code", &code.to_string()), ("stderr", stderr)],
            ),
            TcError::AuthRequired => tr.t("tc.error.auth"),
            TcError::UnsafeState(reason) => tr.t_with("tc.error.unsafe", &[("reason", reason)]),
        }
    }
}

fn stderr_indicates_absent(stderr: &str) -> bool {
    let stderr = stderr.to_lowercase();
    stderr.contains("no such file or directory")
        || stderr.contains("нет такого файла или каталога")
        || stderr.contains("cannot find device")
        || stderr.contains("cannot find specified qdisc on specified device")
        || stderr.contains("invalid handle")
        || stderr.contains("no such device")
        || stderr.contains("does not exist")
}

pub fn is_not_found(err: &TcError) -> bool {
    match err {
        TcError::Command(_, stderr) => stderr_indicates_absent(stderr),
        _ => false,
    }
}

pub const TC_PATHS: [&str; 4] = ["/usr/sbin/tc", "/sbin/tc", "/usr/bin/tc", "/bin/tc"];
pub const IP_PATHS: [&str; 4] = ["/usr/sbin/ip", "/sbin/ip", "/usr/bin/ip", "/bin/ip"];
pub const MODPROBE_PATHS: [&str; 4] = [
    "/sbin/modprobe",
    "/usr/sbin/modprobe",
    "/usr/bin/modprobe",
    "/bin/modprobe",
];
pub const PKEXEC_PATHS: [&str; 2] = ["/usr/bin/pkexec", "/bin/pkexec"];

/// Abstraction used by lifecycle tests. Production commands still use the
/// direct/PolicyKit execution paths in `run_tc`.
#[cfg(test)]
pub trait TcRunner {
    fn run(&self, args: &[&str]) -> Result<String, TcError>;
    fn run_readonly(&self, args: &[&str]) -> Result<String, TcError>;
}

#[cfg(test)]
thread_local! {
    static TEST_RUNNER: RefCell<Option<Rc<dyn TcRunner>>> = const { RefCell::new(None) };
}

#[cfg(test)]
pub fn set_test_runner(runner: Rc<dyn TcRunner>) {
    TEST_RUNNER.with(|slot| *slot.borrow_mut() = Some(runner));
}

#[cfg(test)]
pub fn clear_test_runner() {
    TEST_RUNNER.with(|slot| *slot.borrow_mut() = None);
}

fn binary_for(args: &[&str]) -> Result<PathBuf, TcError> {
    let paths: &[&str] = match args.first().copied() {
        Some("ip") => &IP_PATHS,
        Some("modprobe") => &MODPROBE_PATHS,
        _ => &TC_PATHS,
    };
    helpers::first_existing(paths).ok_or_else(|| {
        let program = args.first().copied().unwrap_or("tc");
        TcError::Io(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!("{program} not found in standard system paths"),
        ))
    })
}

fn pkexec_for() -> Result<PathBuf, TcError> {
    helpers::first_existing(&PKEXEC_PATHS).ok_or_else(|| {
        TcError::Io(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "pkexec not found in standard system paths",
        ))
    })
}

pub fn run_tc(args: &[&str]) -> Result<String, TcError> {
    #[cfg(test)]
    if let Some(runner) = TEST_RUNNER.with(|slot| slot.borrow().clone()) {
        return runner.run(args);
    }
    if nix::unistd::geteuid().is_root() {
        run_tc_direct(args)
    } else {
        run_tc_via_pkexec(args)
    }
}

fn run_tc_readonly(args: &[&str]) -> Result<String, TcError> {
    #[cfg(test)]
    if let Some(runner) = TEST_RUNNER.with(|slot| slot.borrow().clone()) {
        return runner.run_readonly(args);
    }
    run_tc_direct(args)
}

fn direct_args<'a>(args: &'a [&'a str]) -> &'a [&'a str] {
    match args.first().copied() {
        Some("ip") | Some("modprobe") | Some("tc") => args.get(1..).unwrap_or(&[]),
        _ => args,
    }
}

fn run_tc_direct(args: &[&str]) -> Result<String, TcError> {
    let binary = binary_for(args)?;
    let direct_args = direct_args(args);
    tracing::debug!(binary = %binary.display(), args = ?direct_args, "invoking command directly");
    let output = Command::new(binary)
        .args(direct_args)
        .output()
        .map_err(TcError::Io)?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let code = output.status.code().unwrap_or(-1);
        if stderr_indicates_absent(&stderr) {
            tracing::debug!(code, stderr = %stderr, "tc target already absent");
        } else {
            tracing::warn!(code, stderr = %stderr, "tc direct failed");
        }
        Err(TcError::Command(code, stderr))
    }
}

fn run_tc_via_pkexec(args: &[&str]) -> Result<String, TcError> {
    let helper = config::helper_path();
    let pkexec = pkexec_for()?;
    tracing::debug!(helper = %helper.display(), args = ?args, "invoking pkexec helper");
    let mut cmd = Command::new(pkexec);
    cmd.arg(&helper);
    for arg in args {
        cmd.arg(arg);
    }
    let output = cmd.output().map_err(TcError::Io)?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let code = output.status.code().unwrap_or(-1);
        if code != 126 && stderr_indicates_absent(&stderr) {
            tracing::debug!(code, stderr = %stderr, "tc target already absent");
        } else {
            tracing::warn!(code, stderr = %stderr, "pkexec helper failed");
        }
        if code == 126 {
            Err(TcError::AuthRequired)
        } else {
            Err(TcError::Command(code, stderr))
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct QdiscInfo {
    kind: String,
    #[serde(default)]
    handle: Option<String>,
    #[serde(default)]
    root: Option<bool>,
    #[serde(flatten)]
    extra: serde_json::Map<String, serde_json::Value>,
}

/// A foreign qdisc is identified by both a human-readable description and a
/// canonical fingerprint of the complete qdisc tree. The fingerprint prevents
/// a changed qdisc from reusing an earlier confirmation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForeignQdisc {
    pub description: String,
    pub fingerprint: String,
}

impl std::fmt::Display for ForeignQdisc {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.description)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RootQdiscStatus {
    Absent,
    /// The handle alone is not proof of ownership. Keep the complete tree
    /// fingerprint so a changed qdisc cannot inherit BadWire's permissions.
    Ours(ForeignQdisc),
    /// A recognized kernel-default root qdisc: safe to replace during Start,
    /// never delete during cleanup.
    Default,
    Foreign(ForeignQdisc),
}

impl RootQdiscStatus {
    pub fn confirmation(&self) -> Option<&ForeignQdisc> {
        match self {
            RootQdiscStatus::Ours(qdisc) | RootQdiscStatus::Foreign(qdisc) => Some(qdisc),
            RootQdiscStatus::Absent | RootQdiscStatus::Default => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IngressQdiscStatus {
    Absent,
    Ours,
    Foreign(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IfbStatus {
    Absent,
    Ours,
    /// An IFB created by the current invocation but not configured yet, or
    /// still carrying only its default qdisc. Never owned during Start/Stop.
    Partial,
    Foreign(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartSafety {
    pub root_qdisc: RootQdiscStatus,
    pub ifb: IfbStatus,
    pub ingress: IngressQdiscStatus,
}

fn parse_qdiscs(json: &str) -> Result<Vec<QdiscInfo>, TcError> {
    serde_json::from_str(json)
        .map_err(|e| TcError::Command(-1, format!("cannot parse tc JSON output: {e}")))
}

fn parse_json_array(json: &str, what: &str) -> Result<Vec<serde_json::Value>, TcError> {
    serde_json::from_str(json)
        .map_err(|e| TcError::Command(-1, format!("cannot parse {what} JSON output: {e}")))
}

fn trimmed_nonempty(s: Option<&str>) -> Option<&str> {
    s.map(str::trim).filter(|t| !t.is_empty())
}

fn describe_qdisc(qdisc: &QdiscInfo) -> String {
    match trimmed_nonempty(qdisc.handle.as_deref()) {
        Some(handle) => format!("{} {}", qdisc.kind, handle),
        None => qdisc.kind.clone(),
    }
}

/// JSON object key order is not significant to tc. Canonicalize it before
/// using the value as a confirmation token.
fn canonical_json(value: serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::Object(map) => {
            let mut entries: Vec<_> = map.into_iter().collect();
            entries.sort_by(|a, b| a.0.cmp(&b.0));
            let mut sorted = serde_json::Map::new();
            for (key, value) in entries {
                sorted.insert(key, canonical_json(value));
            }
            serde_json::Value::Object(sorted)
        }
        serde_json::Value::Array(values) => {
            serde_json::Value::Array(values.into_iter().map(canonical_json).collect())
        }
        other => other,
    }
}

fn qdisc_tree_fingerprint(qdiscs: &[QdiscInfo]) -> Result<String, TcError> {
    let mut values = qdiscs
        .iter()
        .map(serde_json::to_value)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| TcError::Command(-1, format!("cannot fingerprint qdisc JSON output: {e}")))?;
    values.sort_by_key(|value| canonical_json(value.clone()).to_string());
    Ok(canonical_json(serde_json::Value::Array(values)).to_string())
}

fn foreign_qdisc(qdisc: &QdiscInfo, qdiscs: &[QdiscInfo]) -> Result<ForeignQdisc, TcError> {
    let additional = qdiscs
        .iter()
        .filter(|q| q.kind != "ingress")
        .count()
        .saturating_sub(1);
    let description = if additional == 0 {
        describe_qdisc(qdisc)
    } else {
        format!(
            "{} (+{} additional qdisc(s))",
            describe_qdisc(qdisc),
            additional
        )
    };
    Ok(ForeignQdisc {
        description,
        fingerprint: qdisc_tree_fingerprint(qdiscs)?,
    })
}

fn owned_root_qdisc(qdisc: &QdiscInfo, qdiscs: &[QdiscInfo]) -> Result<ForeignQdisc, TcError> {
    let mut owned = foreign_qdisc(qdisc, qdiscs)?;
    // Ingress is managed independently and is removed before the root during
    // Stop. Including it would make a valid owned root fail its fingerprint check.
    let root_tree: Vec<QdiscInfo> = qdiscs
        .iter()
        .filter(|q| q.kind != "ingress")
        .cloned()
        .collect();
    owned.fingerprint = qdisc_tree_fingerprint(&root_tree)?;
    Ok(owned)
}

const DEFAULT_ROOT_KINDS: [&str; 8] = [
    "fq",
    "fq_codel",
    "pfifo_fast",
    "sfq",
    "mq",
    "prio",
    "noqueue",
    "noop",
];

fn options_are_empty(qdisc: &QdiscInfo) -> bool {
    match qdisc.extra.get("options") {
        None | Some(serde_json::Value::Null) => true,
        Some(serde_json::Value::Object(options)) => options.is_empty(),
        Some(_) => false,
    }
}

/// Default (kernel) options: empty, or the complete standard fq_codel set.
fn is_default_options(qdisc: &QdiscInfo) -> bool {
    if options_are_empty(qdisc) {
        return true;
    }

    // fq_codel is the usual default on current kernels. Accept its complete
    // standard option set, but do not silently replace a customized variant.
    if qdisc.kind == "fq_codel" {
        let standard = serde_json::json!({
            "limit": 10240,
            "flows": 1024,
            "quantum": 1514,
            "target": 4999,
            "interval": 99999,
            "memory_limit": 33554432,
            "ecn": true,
            "drop_batch": 64
        });
        return qdisc
            .extra
            .get("options")
            .is_some_and(|options| canonical_json(options.clone()) == canonical_json(standard));
    }
    false
}

fn is_default_root(qdisc: &QdiscInfo) -> bool {
    qdisc.handle.as_deref() == Some("0:")
        && DEFAULT_ROOT_KINDS.contains(&qdisc.kind.as_str())
        && is_default_options(qdisc)
}

/// Kernel-default multi-queue tree: an `mq` root with handle `0:` plus one
/// default child qdisc per hardware queue. Such a tree is what the kernel
/// installs on multi-queue NICs, so replacing it must not require a takeover
/// confirmation. Any non-default child (or a customized `mq` root) keeps the
/// tree foreign.
fn is_default_parent_tree(root: &QdiscInfo, qdiscs: &[QdiscInfo]) -> bool {
    if root.handle.as_deref() != Some("0:") || root.kind != "mq" || !is_default_options(root) {
        return false;
    }
    qdiscs
        .iter()
        .filter(|q| q.root != Some(true) && q.kind != "ingress")
        .all(|child| DEFAULT_ROOT_KINDS.contains(&child.kind.as_str()) && is_default_options(child))
}

fn root_qdisc_status_in_json(json: &str) -> Result<RootQdiscStatus, TcError> {
    let qdiscs = parse_qdiscs(json)?;
    let mut roots = qdiscs.iter().filter(|q| q.root == Some(true));
    let Some(qdisc) = roots.next() else {
        if qdiscs.iter().any(|q| q.kind != "ingress") {
            return Err(TcError::UnsafeState(
                "qdisc output contains no root qdisc".into(),
            ));
        }
        return Ok(RootQdiscStatus::Absent);
    };
    if roots.next().is_some() {
        return Err(TcError::UnsafeState("multiple root qdiscs".into()));
    }

    let non_ingress_count = qdiscs.iter().filter(|q| q.kind != "ingress").count();
    let marker = format!("{BADWIRE_HANDLE}:");
    if non_ingress_count == 1
        && qdisc.kind == "netem"
        && qdisc.handle.as_deref() == Some(marker.as_str())
    {
        Ok(RootQdiscStatus::Ours(owned_root_qdisc(qdisc, &qdiscs)?))
    } else if (non_ingress_count == 1 && is_default_root(qdisc))
        || is_default_parent_tree(qdisc, &qdiscs)
    {
        Ok(RootQdiscStatus::Default)
    } else {
        Ok(RootQdiscStatus::Foreign(foreign_qdisc(qdisc, &qdiscs)?))
    }
}

pub fn root_qdisc_status(iface: &str) -> Result<RootQdiscStatus, TcError> {
    let out = run_tc_readonly(&["-j", "qdisc", "show", "dev", iface])?;
    root_qdisc_status_in_json(&out)
}

fn ifb_link_is_ifb(link: &serde_json::Value) -> bool {
    let info_kind = link
        .get("linkinfo")
        .and_then(|v| v.as_object())
        .and_then(|info| info.get("info_kind"))
        .and_then(|v| v.as_str());
    if let Some(kind) = info_kind {
        return kind == "ifb";
    }
    link.get("link_type").and_then(|v| v.as_str()) == Some("ifb")
        || link.get("type").and_then(|v| v.as_str()) == Some("ifb")
}

fn is_default_ifb_root(qdisc: &QdiscInfo) -> bool {
    is_default_root(qdisc)
}

pub fn ifb_status() -> Result<IfbStatus, TcError> {
    let out = match run_tc_readonly(&["ip", "-details", "-j", "link", "show", "dev", IFB_DEV]) {
        Ok(out) => out,
        Err(e) if is_not_found(&e) => return Ok(IfbStatus::Absent),
        Err(e) => return Err(e),
    };
    let links = parse_json_array(&out, "ip link")?;
    if links.is_empty() {
        return Ok(IfbStatus::Absent);
    }
    if links.len() != 1
        || links[0].get("ifname").and_then(|v| v.as_str()) != Some(IFB_DEV)
        || !ifb_link_is_ifb(&links[0])
    {
        return Ok(IfbStatus::Foreign(
            "device named bwifb0 is not an unambiguous IFB link".into(),
        ));
    }

    let qdisc_out = run_tc_readonly(&["-j", "qdisc", "show", "dev", IFB_DEV])?;
    let qdiscs = parse_qdiscs(&qdisc_out)?;
    let filters_out = run_tc_readonly(&["-j", "filter", "show", "dev", IFB_DEV])?;
    let filters = parse_json_array(&filters_out, "tc filter")?;
    if filters.is_empty()
        && (qdiscs.is_empty()
            || (qdiscs.len() == 1
                && qdiscs[0].root == Some(true)
                && is_default_ifb_root(&qdiscs[0])))
    {
        return Ok(IfbStatus::Partial);
    }
    match root_qdisc_status_in_json(&qdisc_out)? {
        RootQdiscStatus::Default => Ok(IfbStatus::Foreign(
            "IFB device has an ambiguous default qdisc state".into(),
        )),
        RootQdiscStatus::Foreign(description) => Ok(IfbStatus::Foreign(description.to_string())),
        RootQdiscStatus::Absent if qdiscs.is_empty() && filters.is_empty() => {
            Ok(IfbStatus::Partial)
        }
        RootQdiscStatus::Absent => Ok(IfbStatus::Foreign(
            "IFB device exists without a completely empty BadWire state".into(),
        )),
        RootQdiscStatus::Ours(_) => {
            let marker = format!("{BADWIRE_HANDLE}:");
            let only_our_root = qdiscs.len() == 1
                && qdiscs.iter().any(|q| {
                    q.root == Some(true)
                        && q.kind == "netem"
                        && q.handle.as_deref() == Some(marker.as_str())
                });
            if !only_our_root {
                return Ok(IfbStatus::Foreign(
                    "IFB device has additional qdiscs".into(),
                ));
            }
            if !filters.is_empty() {
                return Ok(IfbStatus::Foreign(
                    "IFB device has filters not owned by BadWire".into(),
                ));
            }
            Ok(IfbStatus::Ours)
        }
    }
}

/// `tc -j filter show` can return several records for one u32 filter:
/// metadata records followed by the record containing match/actions. Accept
/// only one detailed u32 filter at the default priority and require its single
/// action to be exactly BadWire's redirect. Metadata for another filter makes
/// the result ambiguous, so ownership is not assumed.
fn filter_redirects_to_our_ifb(filters: &[serde_json::Value]) -> bool {
    if filters.is_empty()
        || !filters.iter().all(|value| {
            value.get("protocol").and_then(|v| v.as_str()) == Some("all")
                && value.get("kind").and_then(|v| v.as_str()) == Some("u32")
                && value.get("chain").and_then(|v| v.as_u64()) == Some(0)
                && value.get("pref").and_then(|v| v.as_u64()) == Some(49152)
        })
    {
        return false;
    }

    let detailed: Vec<&serde_json::Value> = filters
        .iter()
        .filter(|value| {
            value
                .get("options")
                .and_then(|v| v.as_object())
                .and_then(|options| options.get("match"))
                .is_some()
        })
        .collect();
    if detailed.len() != 1 {
        return false;
    }
    let filter = detailed[0];
    let Some(options) = filter.get("options").and_then(|v| v.as_object()) else {
        return false;
    };
    let Some(actions) = options.get("actions").and_then(|v| v.as_array()) else {
        return false;
    };
    if actions.len() != 1 {
        return false;
    }
    let Some(action) = actions[0].as_object() else {
        return false;
    };
    if action.get("kind").and_then(|v| v.as_str()) != Some("mirred")
        || action.get("mirred_action").and_then(|v| v.as_str()) != Some("redirect")
        || action.get("direction").and_then(|v| v.as_str()) != Some("egress")
        || action.get("to_dev").and_then(|v| v.as_str()) != Some(IFB_DEV)
    {
        return false;
    }

    let Some(match_) = options.get("match").and_then(|v| v.as_object()) else {
        return false;
    };
    match_.get("value").and_then(|v| v.as_str()) == Some("0")
        && match_.get("mask").and_then(|v| v.as_str()) == Some("0")
        && match_.get("offmask").and_then(|v| v.as_str()) == Some("")
        && (match_.get("off").and_then(|v| v.as_u64()) == Some(0)
            || match_.get("off").and_then(|v| v.as_str()) == Some("0"))
}

fn ingress_status_with_ifb(iface: &str, ifb: &IfbStatus) -> Result<IngressQdiscStatus, TcError> {
    let out = run_tc_readonly(&["-j", "qdisc", "show", "dev", iface])?;
    let qdiscs = parse_qdiscs(&out)?;
    let ingress: Vec<&QdiscInfo> = qdiscs
        .iter()
        .filter(|q| q.kind == "ingress" || q.handle.as_deref() == Some("ffff:"))
        .collect();
    if ingress.is_empty() {
        return Ok(IngressQdiscStatus::Absent);
    }
    if ingress.len() != 1
        || ingress[0].kind != "ingress"
        || ingress[0].handle.as_deref() != Some("ffff:")
    {
        return Ok(IngressQdiscStatus::Foreign(
            "multiple or unsupported ingress qdiscs".into(),
        ));
    }
    if matches!(ifb, IfbStatus::Foreign(_)) {
        return Ok(IngressQdiscStatus::Foreign(
            "ingress qdisc without BadWire IFB ownership".into(),
        ));
    }
    let filters = run_tc_readonly(&["-j", "filter", "show", "dev", iface, "parent", "ffff:"])?;
    let filters = parse_json_array(&filters, "tc filter")?;
    if filter_redirects_to_our_ifb(&filters) {
        Ok(IngressQdiscStatus::Ours)
    } else {
        Ok(IngressQdiscStatus::Foreign(
            "ingress qdisc/filter does not exactly match BadWire redirect".into(),
        ))
    }
}

pub fn ingress_status(iface: &str) -> Result<IngressQdiscStatus, TcError> {
    let ifb = ifb_status()?;
    ingress_status_with_ifb(iface, &ifb)
}

/// Inspect all resources that Start may change. Foreign IFB/ingress state is an
/// error; a foreign root qdisc is returned separately so the UI can ask first.
pub fn check_start(iface: &str, use_out: bool, use_in: bool) -> Result<StartSafety, TcError> {
    let ifb = if use_in {
        ifb_status()?
    } else {
        IfbStatus::Absent
    };
    if let IfbStatus::Foreign(reason) = &ifb {
        return Err(TcError::UnsafeState(format!("IFB: {reason}")));
    }
    if matches!(&ifb, IfbStatus::Partial) {
        return Err(TcError::UnsafeState(
            "IFB: incomplete state; refusing to reuse it".into(),
        ));
    }

    let ingress = if use_in {
        ingress_status_with_ifb(iface, &ifb)?
    } else {
        IngressQdiscStatus::Absent
    };
    if let IngressQdiscStatus::Foreign(reason) = &ingress {
        return Err(TcError::UnsafeState(format!("ingress: {reason}")));
    }

    let root_qdisc = if use_out {
        root_qdisc_status(iface)?
    } else {
        RootQdiscStatus::Absent
    };
    Ok(StartSafety {
        root_qdisc,
        ifb,
        ingress,
    })
}

fn run_delete(args: &[&str]) -> Result<(), TcError> {
    match run_tc(args) {
        Ok(_) => Ok(()),
        Err(e) if is_not_found(&e) => Ok(()),
        Err(e) => Err(e),
    }
}

pub fn delete_our_root(iface: &str, expected_fingerprint: Option<&str>) -> Result<(), TcError> {
    match root_qdisc_status(iface)? {
        RootQdiscStatus::Absent | RootQdiscStatus::Default => Ok(()),
        RootQdiscStatus::Ours(qdisc) => {
            let owned = match expected_fingerprint {
                Some(fp) => fp == qdisc.fingerprint.as_str(),
                None => true,
            };
            if !owned {
                return Err(TcError::UnsafeState(format!(
                    "refusing to delete root qdisc {} with an unverified fingerprint",
                    qdisc.description
                )));
            }
            run_delete(&["qdisc", "del", "dev", iface, "root"])
        }
        RootQdiscStatus::Foreign(qdisc) => Err(TcError::UnsafeState(format!(
            "refusing to delete foreign root qdisc {}",
            qdisc.description
        ))),
    }
}

pub fn delete_our_ingress(iface: &str) -> Result<(), TcError> {
    match ingress_status(iface)? {
        IngressQdiscStatus::Absent => Ok(()),
        IngressQdiscStatus::Ours => run_delete(&["qdisc", "del", "dev", iface, "ingress"]),
        IngressQdiscStatus::Foreign(reason) => Err(TcError::UnsafeState(format!(
            "refusing to delete foreign ingress qdisc: {reason}"
        ))),
    }
}

pub fn delete_our_ifb() -> Result<(), TcError> {
    match ifb_status()? {
        IfbStatus::Absent => Ok(()),
        IfbStatus::Ours => run_delete(&["ip", "link", "del", IFB_DEV]),
        IfbStatus::Partial => Err(TcError::UnsafeState(
            "refusing to delete an unconfirmed partial IFB device".into(),
        )),
        IfbStatus::Foreign(reason) => Err(TcError::UnsafeState(format!(
            "refusing to delete foreign IFB device: {reason}"
        ))),
    }
}

fn ingress_qdisc_absent(iface: &str) -> Result<bool, TcError> {
    let out = run_tc_readonly(&["-j", "qdisc", "show", "dev", iface])?;
    let qdiscs = parse_qdiscs(&out)?;
    Ok(!qdiscs
        .iter()
        .any(|q| q.kind == "ingress" || q.handle.as_deref() == Some("ffff:")))
}

/// Roll back only resources that were absent before this Start. A partial
/// IFB/ingress state is removable only when it is exactly the state left by
/// our own successful add step; foreign or ambiguous state is kept.
fn delete_created_ingress(iface: &str, ifb_created: bool) -> Result<(), TcError> {
    let out = run_tc_readonly(&["-j", "qdisc", "show", "dev", iface])?;
    let qdiscs = parse_qdiscs(&out)?;
    let ingress: Vec<&QdiscInfo> = qdiscs
        .iter()
        .filter(|q| q.kind == "ingress" || q.handle.as_deref() == Some("ffff:"))
        .collect();
    if ingress.is_empty() {
        return Ok(());
    }
    if ingress.len() != 1
        || ingress[0].kind != "ingress"
        || ingress[0].handle.as_deref() != Some("ffff:")
    {
        return Err(TcError::UnsafeState(
            "created ingress qdisc is missing or ambiguous".into(),
        ));
    }

    let ifb = ifb_status()?;
    let ifb_safe = match &ifb {
        IfbStatus::Ours => true,
        IfbStatus::Partial | IfbStatus::Absent => ifb_created,
        IfbStatus::Foreign(_) => false,
    };
    if !ifb_safe {
        return Err(TcError::UnsafeState(
            "cannot verify IFB ownership during rollback".into(),
        ));
    }

    let filters_out = run_tc_readonly(&["-j", "filter", "show", "dev", iface, "parent", "ffff:"])?;
    let filters = parse_json_array(&filters_out, "tc filter")?;
    if !filters.is_empty() && !filter_redirects_to_our_ifb(&filters) {
        return Err(TcError::UnsafeState(
            "created ingress has foreign or ambiguous filters".into(),
        ));
    }
    run_delete(&["qdisc", "del", "dev", iface, "ingress"])
}

fn delete_created_ifb() -> Result<(), TcError> {
    match ifb_status()? {
        IfbStatus::Absent => Ok(()),
        IfbStatus::Ours | IfbStatus::Partial => run_delete(&["ip", "link", "del", IFB_DEV]),
        IfbStatus::Foreign(reason) => Err(TcError::UnsafeState(format!(
            "refusing to delete foreign IFB device during rollback: {reason}"
        ))),
    }
}

pub fn rollback_created(
    iface: &str,
    ifb_created: bool,
    ingress_created: bool,
) -> Result<(), TcError> {
    if ingress_created {
        delete_created_ingress(iface, ifb_created)?;
    }
    if !ifb_created {
        return Ok(());
    }
    if !ingress_qdisc_absent(iface)? {
        return Err(TcError::UnsafeState(
            "ingress qdisc still present; keeping IFB during rollback".into(),
        ));
    }
    delete_created_ifb()
}

/// Startup recovery uses the journal's initial-state flags. Partial resources
/// are accepted only when the corresponding resource was absent before Start;
/// fully owned resources are always eligible for stale cleanup.
pub fn delete_stale_ingress(
    iface: &str,
    allow_partial: bool,
    allow_partial_ifb: bool,
) -> Result<(), TcError> {
    if allow_partial {
        delete_created_ingress(iface, allow_partial_ifb)
    } else {
        delete_our_ingress(iface)
    }
}

pub fn delete_stale_ifb(allow_partial: bool) -> Result<(), TcError> {
    if allow_partial {
        delete_created_ifb()
    } else {
        delete_our_ifb()
    }
}

fn normalize_number(s: &str) -> Result<String, ()> {
    let s = s.trim();
    if s.is_empty() {
        return Err(());
    }
    let v: f64 = s.parse().map_err(|_| ())?;
    if !v.is_finite() || v < 0.0 {
        return Err(());
    }
    Ok(format!("{}", v))
}

#[derive(Debug, Clone)]
pub enum NetemError {
    DelayInvalid,
    JitterInvalid(String),
    PctInvalid(&'static str, String),
    PctOutOfRange(&'static str, String),
    DistInvalid(String),
    DistNeedsJitter,
    DistNeedsDelay,
    DistNeedsNonZeroJitter,
    LossModelInvalid(String),
    RequiresParam(String, &'static str),
    RequiresOrder(String, &'static str, &'static str),
    ReorderNeedsDelay,
    LimitInvalid(String),
    RateUnitInvalid(String),
    RateNeedsValue,
    RateInvalid(String),
    RateNonPositive,
}

impl NetemError {
    pub fn message(&self, tr: &Translator) -> String {
        match self {
            NetemError::DelayInvalid => tr.t("error.delay_invalid"),
            NetemError::JitterInvalid(v) => tr.t_with("error.jitter_invalid", &[("value", v)]),
            NetemError::PctInvalid(n, v) => {
                tr.t_with("error.pct_invalid", &[("name", &tr.t(n)), ("value", v)])
            }
            NetemError::PctOutOfRange(n, v) => tr.t_with(
                "error.pct_out_of_range",
                &[("name", &tr.t(n)), ("value", v)],
            ),
            NetemError::DistInvalid(v) => tr.t_with("error.dist_invalid", &[("value", v)]),
            NetemError::DistNeedsJitter => tr.t("error.distribution_needs_jitter"),
            NetemError::DistNeedsDelay => tr.t("error.dist_needs_delay"),
            NetemError::DistNeedsNonZeroJitter => tr.t("error.dist_needs_nonzero_jitter"),
            NetemError::LossModelInvalid(v) => {
                tr.t_with("error.loss_model_invalid", &[("value", v)])
            }
            NetemError::RequiresParam(m, p) => {
                tr.t_with("error.requires_param", &[("model", m), ("param", p)])
            }
            NetemError::RequiresOrder(m, a, b) => tr.t_with(
                "error.requires_order",
                &[("model", m), ("first", a), ("second", b)],
            ),
            NetemError::ReorderNeedsDelay => tr.t("error.reorder_needs_delay"),
            NetemError::LimitInvalid(v) => tr.t_with("error.limit_invalid", &[("value", v)]),
            NetemError::RateUnitInvalid(v) => tr.t_with("error.rate_unit_invalid", &[("value", v)]),
            NetemError::RateNeedsValue => tr.t("error.rate_needs_value"),
            NetemError::RateInvalid(v) => tr.t_with("error.rate_invalid", &[("value", v)]),
            NetemError::RateNonPositive => tr.t("error.rate_nonpositive"),
        }
    }
}

fn validate_pct(name: &'static str, value: &str) -> Result<String, NetemError> {
    let v = normalize_number(value).map_err(|_| NetemError::PctInvalid(name, value.to_string()))?;
    let vf: f64 = v
        .parse()
        .map_err(|_| NetemError::PctInvalid(name, value.to_string()))?;
    if !(0.0..=100.0).contains(&vf) {
        return Err(NetemError::PctOutOfRange(name, value.to_string()));
    }
    Ok(v)
}

pub fn build_netem_args(params: &ParsedParams) -> Result<Vec<String>, NetemError> {
    let mut args: Vec<String> = Vec::new();

    let delay_norm = normalize_number(&params.delay).map_err(|_| NetemError::DelayInvalid)?;
    let delay_zero = delay_norm == "0";
    args.push("delay".into());
    args.push(format!("{}ms", delay_norm));

    let mut jitter_zero = true;
    if let Some(j) = &params.jitter {
        let v = normalize_number(j).map_err(|_| NetemError::JitterInvalid(j.clone()))?;
        jitter_zero = v == "0";
        args.push(format!("{}ms", v));
    }

    if let Some(dist) = &params.distribution {
        let d = dist.trim();
        if !d.is_empty() {
            if !matches!(d, "normal" | "pareto" | "paretonormal") {
                return Err(NetemError::DistInvalid(d.to_string()));
            }
            let has_jitter = params
                .jitter
                .as_deref()
                .map(|j| !j.trim().is_empty())
                .unwrap_or(false);
            if !has_jitter {
                return Err(NetemError::DistNeedsJitter);
            }
            if delay_zero {
                return Err(NetemError::DistNeedsDelay);
            }
            if jitter_zero {
                return Err(NetemError::DistNeedsNonZeroJitter);
            }
            args.push("distribution".into());
            args.push(d.to_string());
        }
    }

    let loss_model = params.loss_model.as_deref().unwrap_or("random");
    match loss_model {
        "random" => {
            if let Some(l) = &params.loss {
                add_random_loss(&mut args, l, params.loss_corr.as_deref())?;
            }
        }
        "gemodel" | "state" => {
            let p13 = params
                .gemodel_p13
                .as_deref()
                .ok_or_else(|| NetemError::RequiresParam(loss_model.to_string(), "P13"))?;
            let p13n = validate_pct("P13", p13)?;
            let p31 = trimmed_nonempty(params.gemodel_p31.as_deref());
            let p32 = trimmed_nonempty(params.gemodel_p32.as_deref());
            let p23 = trimmed_nonempty(params.gemodel_p23.as_deref());
            if p32.is_some() && p31.is_none() {
                return Err(NetemError::RequiresOrder(
                    loss_model.to_string(),
                    "P31",
                    "P32",
                ));
            }
            if p23.is_some() && p32.is_none() {
                return Err(NetemError::RequiresOrder(
                    loss_model.to_string(),
                    "P32",
                    "P23",
                ));
            }
            let mut vals = vec![p13n];
            if let Some(v) = p31 {
                vals.push(validate_pct("P31", v)?);
            }
            if let Some(v) = p32 {
                vals.push(validate_pct("P32", v)?);
            }
            if let Some(v) = p23 {
                vals.push(validate_pct("P23", v)?);
            }
            args.push("loss".into());
            args.push(loss_model.to_string());
            args.extend(vals);
        }
        other => {
            return Err(NetemError::LossModelInvalid(other.to_string()));
        }
    }

    if let Some(r) = &params.reorder {
        if delay_zero {
            return Err(NetemError::ReorderNeedsDelay);
        }
        add_pct_pair(
            &mut args,
            "reorder",
            "param.reorder",
            "param.reorder_corr",
            r,
            params.reorder_corr.as_deref(),
        )?;
    }
    if let Some(c) = &params.corrupt {
        add_pct_pair(
            &mut args,
            "corrupt",
            "param.corrupt",
            "param.corrupt_corr",
            c,
            params.corrupt_corr.as_deref(),
        )?;
    }
    if let Some(d) = &params.duplicate {
        add_pct_pair(
            &mut args,
            "duplicate",
            "param.duplicate",
            "param.duplicate_corr",
            d,
            params.duplicate_corr.as_deref(),
        )?;
    }

    if let Some(l) = &params.limit {
        let s = l.trim();
        if !s.is_empty() && s != "0" && s != "0.0" {
            let v: u64 = s
                .parse()
                .map_err(|_| NetemError::LimitInvalid(s.to_string()))?;
            if v == 0 {
                return Err(NetemError::LimitInvalid(s.to_string()));
            }
            args.push("limit".into());
            args.push(v.to_string());
        }
    }

    if let Some(u) = &params.rate_unit {
        let unit = u.trim();
        if !unit.is_empty() && unit != "none" {
            if !matches!(unit, "bit" | "kbit" | "mbit" | "gbit") {
                return Err(NetemError::RateUnitInvalid(unit.to_string()));
            }
            let vv = params
                .rate_value
                .as_deref()
                .map(str::trim)
                .unwrap_or_default()
                .to_string();
            if vv.is_empty() {
                return Err(NetemError::RateNeedsValue);
            }
            let n = normalize_number(&vv).map_err(|_| NetemError::RateInvalid(vv.clone()))?;
            let nf: f64 = n.parse().map_err(|_| NetemError::RateInvalid(vv.clone()))?;
            if nf <= 0.0 {
                return Err(NetemError::RateNonPositive);
            }
            args.push("rate".into());
            args.push(format!("{}{}", n, unit));
        }
    }

    Ok(args)
}

fn add_random_loss(
    args: &mut Vec<String>,
    value: &str,
    correlation: Option<&str>,
) -> Result<(), NetemError> {
    let v = validate_pct("param.loss", value)?;
    args.push("loss".into());
    args.push("random".into());
    args.push(v);
    if let Some(c) = correlation {
        if !c.trim().is_empty() {
            args.push(validate_pct("param.loss_corr", c)?);
        }
    }
    Ok(())
}

fn add_pct_pair(
    args: &mut Vec<String>,
    tc_name: &'static str,
    name_key: &'static str,
    corr_key: &'static str,
    value: &str,
    correlation: Option<&str>,
) -> Result<(), NetemError> {
    let v = validate_pct(name_key, value)?;
    args.push(tc_name.to_string());
    args.push(v);

    if let Some(corr) = correlation {
        if !corr.trim().is_empty() {
            args.push(validate_pct(corr_key, corr)?);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> ParsedParams {
        ParsedParams {
            delay: "100".into(),
            ..Default::default()
        }
    }

    #[test]
    fn delay_only() {
        let a = build_netem_args(&base()).unwrap();
        assert_eq!(a, vec!["delay", "100ms"]);
    }

    #[test]
    fn delay_with_jitter() {
        let mut p = base();
        p.jitter = Some("50".into());
        let a = build_netem_args(&p).unwrap();
        assert_eq!(a, vec!["delay", "100ms", "50ms"]);
    }

    #[test]
    fn random_loss_with_corr() {
        let mut p = base();
        p.loss = Some("10".into());
        p.loss_corr = Some("20".into());
        let a = build_netem_args(&p).unwrap();
        assert_eq!(a, vec!["delay", "100ms", "loss", "random", "10", "20"]);
    }

    #[test]
    fn gemodel_loss() {
        let mut p = base();
        p.loss_model = Some("gemodel".into());
        p.gemodel_p13 = Some("1".into());
        p.gemodel_p31 = Some("10".into());
        p.gemodel_p32 = Some("90".into());
        p.gemodel_p23 = Some("0.1".into());
        let a = build_netem_args(&p).unwrap();
        assert_eq!(
            a,
            vec!["delay", "100ms", "loss", "gemodel", "1", "10", "90", "0.1"]
        );
    }

    #[test]
    fn state_loss() {
        let mut p = base();
        p.loss_model = Some("state".into());
        p.gemodel_p13 = Some("1".into());
        p.gemodel_p31 = Some("10".into());
        p.gemodel_p32 = Some("90".into());
        p.gemodel_p23 = Some("0.1".into());
        let a = build_netem_args(&p).unwrap();
        assert_eq!(
            a,
            vec!["delay", "100ms", "loss", "state", "1", "10", "90", "0.1"]
        );
    }

    #[test]
    fn gemodel_requires_p13() {
        let mut p = base();
        p.loss_model = Some("gemodel".into());
        assert!(build_netem_args(&p).is_err());
    }

    #[test]
    fn full_args() {
        let mut p = base();
        p.delay = "150".into();
        p.jitter = Some("30".into());
        p.loss = Some("5".into());
        p.loss_corr = Some("25".into());
        p.reorder = Some("2".into());
        p.reorder_corr = Some("50".into());
        p.corrupt = Some("1".into());
        p.corrupt_corr = Some("75".into());
        p.duplicate = Some("3".into());
        p.duplicate_corr = Some("80".into());
        let a = build_netem_args(&p).unwrap();
        assert_eq!(
            a,
            vec![
                "delay",
                "150ms",
                "30ms",
                "loss",
                "random",
                "5",
                "25",
                "reorder",
                "2",
                "50",
                "corrupt",
                "1",
                "75",
                "duplicate",
                "3",
                "80",
            ]
        );
    }

    #[test]
    fn rejects_empty_delay() {
        let mut p = base();
        p.delay = "".into();
        assert!(build_netem_args(&p).is_err());
    }

    #[test]
    fn rejects_bad_jitter() {
        let mut p = base();
        p.jitter = Some("abc".into());
        assert!(build_netem_args(&p).is_err());
    }

    #[test]
    fn rejects_out_of_range_loss() {
        let mut p = base();
        p.loss = Some("150".into());
        assert!(build_netem_args(&p).is_err());
    }

    #[test]
    fn normalizes_numbers() {
        let mut p = base();
        p.delay = " 5. ".into();
        p.jitter = Some(".5".into());
        let a = build_netem_args(&p).unwrap();
        assert_eq!(a, vec!["delay", "5ms", "0.5ms"]);
    }

    #[test]
    fn rejects_negative() {
        let mut p = base();
        p.delay = "-5".into();
        assert!(build_netem_args(&p).is_err());
    }

    #[test]
    fn rejects_nan_infinity() {
        let mut p = base();
        p.delay = "inf".into();
        assert!(build_netem_args(&p).is_err());
        p.delay = "NaN".into();
        assert!(build_netem_args(&p).is_err());
    }

    #[test]
    fn reorder_requires_nonzero_delay() {
        let mut p = base();
        p.delay = "0".into();
        p.reorder = Some("2".into());
        assert!(build_netem_args(&p).is_err());
        p.delay = "10".into();
        assert!(build_netem_args(&p).is_ok());
    }

    #[test]
    fn distribution_requires_nonzero_delay_and_jitter() {
        let mut p = base();
        p.jitter = Some("20".into());
        p.distribution = Some("normal".into());
        assert!(build_netem_args(&p).is_ok());

        let mut p = p.clone();
        p.delay = "0".into();
        assert!(build_netem_args(&p).is_err());

        let mut q = base();
        q.jitter = Some("0".into());
        q.distribution = Some("normal".into());
        assert!(build_netem_args(&q).is_err());
    }

    #[test]
    fn root_qdisc_status_classifies_defaults_and_ours() {
        assert_eq!(
            root_qdisc_status_in_json(r#"[{"kind":"fq_codel","handle":"0:","root":true}]"#)
                .unwrap(),
            RootQdiscStatus::Default
        );
        assert_eq!(
            root_qdisc_status_in_json(r#"[{"kind":"pfifo_fast","handle":"0:","root":true}]"#)
                .unwrap(),
            RootQdiscStatus::Default
        );
        assert_eq!(
            root_qdisc_status_in_json(
                r#"[{"kind":"fq_codel","handle":"0:","root":true,"options":{"drop_batch":64,"ecn":true,"memory_limit":33554432,"interval":99999,"target":4999,"quantum":1514,"flows":1024,"limit":10240}}]"#,
            )
            .unwrap(),
            RootQdiscStatus::Default
        );
        assert!(matches!(
            root_qdisc_status_in_json(r#"[{"kind":"netem","handle":"bad0:","root":true}]"#)
                .unwrap(),
            RootQdiscStatus::Ours(_)
        ));
        assert_eq!(
            root_qdisc_status_in_json("[]").unwrap(),
            RootQdiscStatus::Absent
        );
        assert!(root_qdisc_status_in_json("").is_err());
    }

    fn foreign_parts(status: RootQdiscStatus) -> (String, String) {
        match status {
            RootQdiscStatus::Foreign(foreign) => (foreign.description, foreign.fingerprint),
            other => panic!("expected foreign qdisc, got {other:?}"),
        }
    }

    #[test]
    fn root_qdisc_status_detects_user_qdisc_and_fingerprints_options() {
        let (description, fingerprint) = foreign_parts(
            root_qdisc_status_in_json(r#"[{"kind":"htb","handle":"1:","root":true}]"#).unwrap(),
        );
        assert_eq!(description, "htb 1:");
        assert!(!fingerprint.is_empty());

        let (_, changed_fingerprint) = foreign_parts(
            root_qdisc_status_in_json(
                r#"[{"kind":"htb","handle":"1:","root":true,"options":{"rate":"1mbit"}}]"#,
            )
            .unwrap(),
        );
        assert_ne!(fingerprint, changed_fingerprint);

        let (_, first_tree) = foreign_parts(
            root_qdisc_status_in_json(
                r#"[{"kind":"htb","handle":"1:","root":true,"options":{"rate":"1mbit","burst":"1k"}},{"kind":"sfq","handle":"10:","parent":"1:10"}]"#,
            )
            .unwrap(),
        );
        let (_, reordered_tree) = foreign_parts(
            root_qdisc_status_in_json(
                r#"[{"parent":"1:10","handle":"10:","kind":"sfq"},{"options":{"burst":"1k","rate":"1mbit"},"root":true,"handle":"1:","kind":"htb"}]"#,
            )
            .unwrap(),
        );
        assert_eq!(first_tree, reordered_tree);

        let (description, _) = foreign_parts(
            root_qdisc_status_in_json(r#"[{"kind":"fq_codel","handle":"1:","root":true}]"#)
                .unwrap(),
        );
        assert_eq!(description, "fq_codel 1:");

        let (description, _) = foreign_parts(
            root_qdisc_status_in_json(
                r#"[{"kind":"fq_codel","handle":"0:","root":true,"options":{"target":1}}]"#,
            )
            .unwrap(),
        );
        assert_eq!(description, "fq_codel 0:");
    }

    #[test]
    fn root_qdisc_status_marks_additional_children_as_foreign() {
        let foreign_with_child = r#"[{"kind":"fq_codel","handle":"0:","root":true},{"kind":"fq_codel","handle":"8001:","parent":"8001:"}]"#;
        assert!(matches!(
            root_qdisc_status_in_json(foreign_with_child).unwrap(),
            RootQdiscStatus::Foreign(_)
        ));
        let ours_with_child = r#"[{"kind":"netem","handle":"bad0:","root":true},{"kind":"sfq","handle":"10:","parent":"bad0:10"}]"#;
        assert!(matches!(
            root_qdisc_status_in_json(ours_with_child).unwrap(),
            RootQdiscStatus::Foreign(_)
        ));
        let multiple_roots = r#"[{"kind":"htb","handle":"1:","root":true},{"kind":"netem","handle":"bad0:","root":true}]"#;
        assert!(root_qdisc_status_in_json(multiple_roots).is_err());
        assert!(
            root_qdisc_status_in_json(r#"[{"kind":"sfq","handle":"10:","parent":"1:10"}]"#)
                .is_err()
        );
        assert_eq!(
            root_qdisc_status_in_json(r#"[{"kind":"ingress","handle":"ffff:"}]"#).unwrap(),
            RootQdiscStatus::Absent
        );
    }

    #[test]
    fn mq_parent_tree_with_default_children_is_default() {
        // Typical multi-queue NIC: mq root plus one fq_codel per TX queue.
        let tree = r#"[{"kind":"mq","handle":"0:","root":true,"refcnt":2},{"kind":"fq_codel","handle":"8001:","parent":"8001:1","options":{"limit":10240,"flows":1024,"quantum":1514,"target":4999,"interval":99999,"memory_limit":33554432,"ecn":true,"drop_batch":64}},{"kind":"fq_codel","handle":"8002:","parent":"8002:1","options":{"limit":10240,"flows":1024,"quantum":1514,"target":4999,"interval":99999,"memory_limit":33554432,"ecn":true,"drop_batch":64}}]"#;
        assert_eq!(
            root_qdisc_status_in_json(tree).unwrap(),
            RootQdiscStatus::Default
        );

        // Children may also be reported with empty options; pfifo_fast is a
        // default kind too.
        let tree = r#"[{"kind":"mq","handle":"0:","root":true},{"kind":"fq_codel","handle":"8001:","parent":"8001:1"},{"kind":"pfifo_fast","handle":"8002:","parent":"8002:1"}]"#;
        assert_eq!(
            root_qdisc_status_in_json(tree).unwrap(),
            RootQdiscStatus::Default
        );

        // An ingress entry does not affect the classification.
        let tree = r#"[{"kind":"mq","handle":"0:","root":true},{"kind":"fq_codel","handle":"8001:","parent":"8001:1"},{"kind":"ingress","handle":"ffff:","parent":"ffff:"}]"#;
        assert_eq!(
            root_qdisc_status_in_json(tree).unwrap(),
            RootQdiscStatus::Default
        );
    }

    #[test]
    fn mq_parent_tree_with_non_default_children_is_foreign() {
        // A foreign child keeps the whole tree foreign.
        let tree = r#"[{"kind":"mq","handle":"0:","root":true},{"kind":"htb","handle":"1:","parent":"0:1"}]"#;
        assert!(matches!(
            root_qdisc_status_in_json(tree).unwrap(),
            RootQdiscStatus::Foreign(_)
        ));

        // A customized fq_codel child is not the kernel default.
        let tree = r#"[{"kind":"mq","handle":"0:","root":true},{"kind":"fq_codel","handle":"8001:","parent":"8001:1","options":{"limit":5000}}]"#;
        assert!(matches!(
            root_qdisc_status_in_json(tree).unwrap(),
            RootQdiscStatus::Foreign(_)
        ));

        // Our own netem under mq is also not a default tree.
        let tree = r#"[{"kind":"mq","handle":"0:","root":true},{"kind":"netem","handle":"bad0:","parent":"0:1"}]"#;
        assert!(matches!(
            root_qdisc_status_in_json(tree).unwrap(),
            RootQdiscStatus::Foreign(_)
        ));

        // A customized mq root keeps the tree foreign.
        let tree = r#"[{"kind":"mq","handle":"0:","root":true,"options":{"limit":100}},{"kind":"fq_codel","handle":"8001:","parent":"8001:1"}]"#;
        assert!(matches!(
            root_qdisc_status_in_json(tree).unwrap(),
            RootQdiscStatus::Foreign(_)
        ));
    }

    #[test]
    fn root_qdisc_status_reports_root_even_with_ingress() {
        let out = r#"[{"kind":"ingress","handle":"ffff:","parent":"ffff:"},{"kind":"fq_codel","handle":"0:","root":true}]"#;
        assert_eq!(
            root_qdisc_status_in_json(out).unwrap(),
            RootQdiscStatus::Default
        );
        let out = r#"[{"kind":"ingress","handle":"ffff:","parent":"ffff:"},{"kind":"htb","handle":"1:","root":true}]"#;
        let (description, _) = foreign_parts(root_qdisc_status_in_json(out).unwrap());
        assert_eq!(description, "htb 1:");
    }

    #[test]
    fn our_qdisc_json_detection() {
        let yes = |s: &str| {
            assert!(matches!(
                root_qdisc_status_in_json(s).unwrap(),
                RootQdiscStatus::Ours(_)
            ))
        };
        let no = |s: &str| {
            assert!(!matches!(
                root_qdisc_status_in_json(s).unwrap(),
                RootQdiscStatus::Ours(_)
            ))
        };
        yes(r#"[{"kind":"netem","handle":"bad0:","root":true}]"#);
        no(r#"[{"kind":"netem","handle":"1:","root":true}]"#);
        no(r#"[{"kind":"fq_codel","handle":"0:","root":true}]"#);
        no("[]");
    }

    #[test]
    fn owned_root_fingerprint_tracks_options_and_ignores_ingress() {
        let fingerprint = |status: RootQdiscStatus| match status {
            RootQdiscStatus::Ours(qdisc) => qdisc.fingerprint,
            other => panic!("expected owned root, got {other:?}"),
        };
        let base = root_qdisc_status_in_json(r#"[{"kind":"netem","handle":"bad0:","root":true}]"#)
            .unwrap();
        let changed = root_qdisc_status_in_json(
            r#"[{"kind":"netem","handle":"bad0:","root":true,"options":{"delay":"100ms"}}]"#,
        )
        .unwrap();
        let with_ingress = root_qdisc_status_in_json(
            r#"[{"kind":"ingress","handle":"ffff:","parent":"ffff:"},{"kind":"netem","handle":"bad0:","root":true}]"#,
        )
        .unwrap();
        assert_ne!(fingerprint(base.clone()), fingerprint(changed));
        assert_eq!(fingerprint(base), fingerprint(with_ingress));
    }

    #[test]
    fn ifb_link_detection_uses_detailed_linkinfo() {
        let ifb = serde_json::json!({
            "ifname": "bwifb0",
            "link_type": "ether",
            "linkinfo": {"info_kind": "ifb"}
        });
        assert!(ifb_link_is_ifb(&ifb));

        let ethernet = serde_json::json!({
            "ifname": "bwifb0",
            "link_type": "ether",
            "linkinfo": {"info_kind": "dummy"}
        });
        assert!(!ifb_link_is_ifb(&ethernet));

        let conflicting = serde_json::json!({
            "link_type": "ifb",
            "linkinfo": {"info_kind": "dummy"}
        });
        assert!(!ifb_link_is_ifb(&conflicting));

        let legacy = serde_json::json!({"link_type": "ifb"});
        assert!(ifb_link_is_ifb(&legacy));
    }

    #[test]
    fn redirect_filter_accepts_real_tc_json_and_rejects_ambiguity() {
        let metadata = serde_json::json!({
            "protocol": "all", "pref": 49152, "kind": "u32", "chain": 0
        });
        let good = serde_json::json!([
            metadata.clone(),
            {
                "protocol": "all", "pref": 49152, "kind": "u32", "chain": 0,
                "options": {"fh": "800:", "ht_divisor": 1}
            },
            {
                "protocol": "all", "pref": 49152, "kind": "u32", "chain": 0,
                "options": {
                    "fh": "800::800",
                    "match": {"value": "0", "mask": "0", "offmask": "", "off": 0},
                    "actions": [{
                        "kind": "mirred", "mirred_action": "redirect",
                        "direction": "egress", "to_dev": "bwifb0"
                    }]
                }
            }
        ]);
        assert!(filter_redirects_to_our_ifb(good.as_array().unwrap()));

        let mut wrong_dev = good.clone();
        wrong_dev[2]["options"]["actions"][0]["to_dev"] = "eth1".into();
        assert!(!filter_redirects_to_our_ifb(wrong_dev.as_array().unwrap()));

        let mut extra_filter = good.clone();
        extra_filter
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!({
                "protocol": "all", "pref": 49152, "kind": "u32", "chain": 0,
                "options": {"match": {"value": "0", "mask": "0", "offmask": "", "off": 0}}
            }));
        assert!(!filter_redirects_to_our_ifb(
            extra_filter.as_array().unwrap()
        ));

        let mut other_priority = good.clone();
        other_priority
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!({
                "protocol": "all", "pref": 49153, "kind": "u32", "chain": 0
            }));
        assert!(!filter_redirects_to_our_ifb(
            other_priority.as_array().unwrap()
        ));
    }

    #[test]
    fn direct_execution_strips_program_name_only_where_needed() {
        assert_eq!(direct_args(&["ip", "link", "show"]), &["link", "show"]);
        assert_eq!(direct_args(&["modprobe", "ifb"]), &["ifb"]);
        assert_eq!(
            direct_args(&["tc", "-j", "qdisc", "show"]),
            &["-j", "qdisc", "show"]
        );
        assert_eq!(direct_args(&["qdisc", "show"]), &["qdisc", "show"]);
        assert_eq!(
            direct_args(&["-j", "qdisc", "show"]),
            &["-j", "qdisc", "show"]
        );
    }

    #[test]
    fn is_not_found_matches_only_missing_object() {
        let enoent = TcError::Command(
            2,
            "RTNETLINK answers: No such file or directory".to_string(),
        );
        assert!(is_not_found(&enoent));
        let ru = TcError::Command(
            2,
            "RTNETLINK answers: Нет такого файла или каталога".to_string(),
        );
        assert!(is_not_found(&ru));
        let no_dev = TcError::Command(1, "Cannot find device \"bwifb0\"".into());
        assert!(is_not_found(&no_dev));
        let no_qdisc = TcError::Command(
            2,
            "Error: Cannot find specified qdisc on specified device.".into(),
        );
        assert!(is_not_found(&no_qdisc));
        let noop = TcError::Command(2, "Error: Invalid handle.".into());
        assert!(is_not_found(&noop));
        let denied = TcError::Command(2, "RTNETLINK answers: Operation not permitted".into());
        assert!(!is_not_found(&denied));
        assert!(!is_not_found(&TcError::AuthRequired));
        assert!(!is_not_found(&TcError::Io(std::io::Error::other("x"))));
    }

    #[test]
    fn gemodel_requires_contiguous_params() {
        let mut p = base();
        p.loss_model = Some("gemodel".into());
        p.gemodel_p13 = Some("1".into());
        p.gemodel_p32 = Some("50".into());
        assert!(build_netem_args(&p).is_err(), "P32 without P31 must fail");

        let mut p = base();
        p.loss_model = Some("state".into());
        p.gemodel_p13 = Some("1".into());
        p.gemodel_p31 = Some("10".into());
        p.gemodel_p23 = Some("0.1".into());
        assert!(build_netem_args(&p).is_err(), "P23 without P32 must fail");

        let mut p = base();
        p.loss_model = Some("gemodel".into());
        p.gemodel_p13 = Some("1".into());
        assert!(build_netem_args(&p).is_ok(), "P13-only must be allowed");

        let mut p = base();
        p.loss_model = Some("gemodel".into());
        p.gemodel_p13 = Some("1".into());
        p.gemodel_p31 = Some("10".into());
        p.gemodel_p32 = Some("90".into());
        p.gemodel_p23 = Some("0.1".into());
        assert!(build_netem_args(&p).is_ok(), "contiguous params must pass");
    }

    #[test]
    fn with_limit() {
        let mut p = base();
        p.limit = Some("500".into());
        let a = build_netem_args(&p).unwrap();
        assert_eq!(a, vec!["delay", "100ms", "limit", "500"]);
    }

    #[test]
    fn limit_zero_ignored() {
        let mut p = base();
        p.limit = Some("0".into());
        let a = build_netem_args(&p).unwrap();
        assert_eq!(a, vec!["delay", "100ms"]);
    }

    #[test]
    fn limit_invalid() {
        let mut p = base();
        p.limit = Some("10.5".into());
        assert!(build_netem_args(&p).is_err());
    }

    #[test]
    fn with_distribution() {
        let mut p = base();
        p.jitter = Some("20".into());
        p.distribution = Some("normal".into());
        let a = build_netem_args(&p).unwrap();
        assert_eq!(a, vec!["delay", "100ms", "20ms", "distribution", "normal"]);
    }

    #[test]
    fn distribution_without_jitter_fails() {
        let mut p = base();
        p.distribution = Some("pareto".into());
        assert!(build_netem_args(&p).is_err());
    }

    #[test]
    fn invalid_distribution() {
        let mut p = base();
        p.jitter = Some("20".into());
        p.distribution = Some("xyz".into());
        assert!(build_netem_args(&p).is_err());
    }

    #[test]
    fn with_rate() {
        let mut p = base();
        p.rate_value = Some("1".into());
        p.rate_unit = Some("mbit".into());
        let a = build_netem_args(&p).unwrap();
        assert_eq!(a, vec!["delay", "100ms", "rate", "1mbit"]);
    }

    #[test]
    fn rate_without_unit_ignored() {
        let mut p = base();
        p.rate_value = Some("1".into());
        let a = build_netem_args(&p).unwrap();
        assert_eq!(a, vec!["delay", "100ms"]);
    }

    #[test]
    fn rate_without_value_fails() {
        let mut p = base();
        p.rate_unit = Some("mbit".into());
        assert!(build_netem_args(&p).is_err());
    }

    #[test]
    fn rate_empty_value_with_unit_fails() {
        let mut p = base();
        p.rate_value = Some("".into());
        p.rate_unit = Some("mbit".into());
        assert!(build_netem_args(&p).is_err());
    }

    #[test]
    fn invalid_rate_unit() {
        let mut p = base();
        p.rate_value = Some("1".into());
        p.rate_unit = Some("xyz".into());
        assert!(build_netem_args(&p).is_err());
    }

    #[test]
    fn invalid_rate_value() {
        let mut p = base();
        p.rate_value = Some("abc".into());
        p.rate_unit = Some("mbit".into());
        assert!(build_netem_args(&p).is_err());
    }

    #[test]
    fn distribution_and_limit_and_rate_combined() {
        let mut p = base();
        p.delay = "150".into();
        p.jitter = Some("30".into());
        p.distribution = Some("paretonormal".into());
        p.limit = Some("1000".into());
        p.rate_value = Some("2".into());
        p.rate_unit = Some("mbit".into());
        let a = build_netem_args(&p).unwrap();
        assert_eq!(
            a,
            vec![
                "delay",
                "150ms",
                "30ms",
                "distribution",
                "paretonormal",
                "limit",
                "1000",
                "rate",
                "2mbit",
            ]
        );
    }
}
