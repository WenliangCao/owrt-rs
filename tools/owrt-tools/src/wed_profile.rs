//! WED latency telemetry parsers and candidate gate evaluation.

use crate::util::{self, bail};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, PartialEq)]
pub struct CpuDelta {
    pub busy_percent: f64,
    pub per_cpu_busy_percent: BTreeMap<String, f64>,
    pub busy_cpu_seconds: f64,
}

fn stat_busy_total(line: &str) -> Option<(String, u64, u64)> {
    let fields: Vec<&str> = line.split_whitespace().collect();
    if fields.len() < 8 || !fields[0].starts_with("cpu") {
        return None;
    }
    let values: Vec<u64> = fields[1..]
        .iter()
        .filter_map(|field| field.parse().ok())
        .collect();
    if values.len() < 7 {
        return None;
    }
    let total: u64 = values.iter().sum();
    let idle = values[3].saturating_add(values.get(4).copied().unwrap_or(0));
    Some((fields[0].to_owned(), total.saturating_sub(idle), total))
}

fn stat_map(text: &str) -> BTreeMap<String, (u64, u64)> {
    text.lines()
        .filter_map(stat_busy_total)
        .map(|(name, busy, total)| (name, (busy, total)))
        .collect()
}

pub fn parse_proc_stat_cpu(before: &str, after: &str) -> CpuDelta {
    let before = stat_map(before);
    let after = stat_map(after);
    let mut per_cpu = BTreeMap::new();
    let mut busy = 0u64;
    let mut total = 0u64;
    for (name, (after_busy, after_total)) in &after {
        let Some((before_busy, before_total)) = before.get(name) else {
            continue;
        };
        let busy_delta = after_busy.saturating_sub(*before_busy);
        let total_delta = after_total.saturating_sub(*before_total);
        let percent = if total_delta == 0 {
            0.0
        } else {
            busy_delta as f64 * 100.0 / total_delta as f64
        };
        if name == "cpu" {
            busy = busy_delta;
            total = total_delta;
        } else {
            per_cpu.insert(name.clone(), percent);
        }
    }
    CpuDelta {
        busy_percent: if total == 0 {
            0.0
        } else {
            busy as f64 * 100.0 / total as f64
        },
        per_cpu_busy_percent: per_cpu,
        // Linux USER_HZ is 100 on the relevant ARM/OpenWrt targets.
        busy_cpu_seconds: busy as f64 / 100.0,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WedRedStatus {
    pub wed_active: bool,
    pub hw_token_size: u32,
    pub high_mark: u32,
    pub low_mark: u32,
    pub default_high_mark: u32,
    pub default_low_mark: u32,
}

pub fn parse_wed_red_watermark(text: &str) -> Option<WedRedStatus> {
    let values: BTreeMap<&str, u32> = text
        .lines()
        .filter_map(|line| {
            let (key, value) = line.trim().split_once('=')?;
            Some((key.trim(), value.trim().parse().ok()?))
        })
        .collect();
    Some(WedRedStatus {
        wed_active: values.get("wed_active").copied()? != 0,
        hw_token_size: values.get("hw_token_size").copied()?,
        high_mark: values.get("high_mark").copied()?,
        low_mark: values.get("low_mark").copied()?,
        default_high_mark: values.get("default_high_mark").copied()?,
        default_low_mark: values.get("default_low_mark").copied()?,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct WedTxInfo {
    pub tx_bm_free: Option<u32>,
    pub tx_bm_total: Option<u32>,
    pub tx_bm_used: Option<u32>,
    pub wdma_tx_packets: Option<u64>,
    pub wdma_rx_packets: Option<u64>,
}

fn keyed_numbers(line: &str) -> BTreeMap<String, u64> {
    let mut result = BTreeMap::new();
    for token in line.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '=')) {
        if let Some((key, value)) = token.split_once('=') {
            if let Ok(value) = value.parse() {
                result.insert(key.to_ascii_lowercase(), value);
            }
        }
    }
    result
}

pub fn parse_wed_txinfo(text: &str) -> WedTxInfo {
    let mut info = WedTxInfo::default();
    for line in text.lines() {
        let lower = line.to_ascii_lowercase();
        let values = keyed_numbers(line);
        if lower.contains("tx_bm") || lower.contains("txbm") {
            info.tx_bm_free = info.tx_bm_free.or(values.get("free").map(|v| *v as u32));
            info.tx_bm_total = info.tx_bm_total.or(values.get("total").map(|v| *v as u32));
            info.tx_bm_used = info.tx_bm_used.or(values.get("used").map(|v| *v as u32));
        }
        if lower.contains("wdma") && lower.contains("tx") {
            info.wdma_tx_packets = info
                .wdma_tx_packets
                .or(values.get("packets").or(values.get("tx")).copied());
        }
        if lower.contains("wdma") && lower.contains("rx") {
            info.wdma_rx_packets = info
                .wdma_rx_packets
                .or(values.get("packets").or(values.get("rx")).copied());
        }
    }
    if let (Some(total), Some(free)) = (info.tx_bm_total, info.tx_bm_free) {
        info.tx_bm_used.get_or_insert(total.saturating_sub(free));
    }
    info
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HwQueueSnapshot {
    pub max_per_sta_queued: u32,
    pub total_queued: u32,
}

pub fn parse_mt7915_hw_queues(text: &str) -> HwQueueSnapshot {
    let mut max = 0u32;
    let mut total = 0u32;
    for line in text.lines() {
        let mut rest = line;
        while let Some(position) = rest.find("queued:") {
            rest = &rest[position + 7..];
            let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
            if let Ok(queued) = digits.parse::<u32>() {
                max = max.max(queued);
                total = total.saturating_add(queued);
            }
        }
    }
    HwQueueSnapshot {
        max_per_sta_queued: max,
        total_queued: total,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PpeBindEntry {
    pub state: String,
    pub original_tuple: String,
    pub new_tuple: String,
    pub destination: String,
    pub packets: u64,
    pub bytes: u64,
}

fn value_after(tokens: &[&str], keys: &[&str]) -> Option<String> {
    for (index, token) in tokens.iter().enumerate() {
        if let Some((key, value)) = token.split_once('=') {
            if keys.contains(&key.trim_end_matches(':').to_ascii_lowercase().as_str()) {
                return Some(value.trim_matches([',', ';']).to_owned());
            }
        }
        let normalized = token.trim_end_matches(':').to_ascii_lowercase();
        if keys.contains(&normalized.as_str()) {
            if let Some(value) = tokens.get(index + 1) {
                return Some(value.trim_matches([',', ';']).to_owned());
            }
        }
    }
    None
}

fn counter_after(tokens: &[&str], keys: &[&str]) -> Option<u64> {
    value_after(tokens, keys)?.parse().ok()
}

pub fn parse_ppe_bind(text: &str) -> Vec<PpeBindEntry> {
    text.lines()
        .filter_map(|line| {
            let tokens: Vec<&str> = line.split_whitespace().collect();
            if !tokens.contains(&"BND") {
                return None;
            }
            let packets =
                counter_after(&tokens, &["packets", "packet", "pkts", "pkt"]).or_else(|| {
                    tokens
                        .iter()
                        .filter_map(|token| token.parse::<u64>().ok())
                        .next_back()
                })?;
            let bytes = counter_after(&tokens, &["bytes", "byte"]).unwrap_or(0);
            Some(PpeBindEntry {
                state: "BND".to_owned(),
                original_tuple: value_after(&tokens, &["orig", "original", "tuple"])
                    .unwrap_or_default(),
                new_tuple: value_after(&tokens, &["new", "reply"]).unwrap_or_default(),
                destination: if line.contains("WDMA0") {
                    "WDMA0".to_owned()
                } else if line.contains("GDM1") {
                    "GDM1".to_owned()
                } else {
                    String::new()
                },
                packets,
                bytes,
            })
        })
        .collect()
}

pub fn verify_bidirectional_offload(
    before: &[PpeBindEntry],
    after: &[PpeBindEntry],
    flow_tuple: &str,
) -> bool {
    fn matches(entry: &PpeBindEntry, flow_tuple: &str) -> bool {
        flow_tuple.is_empty()
            || entry.original_tuple.contains(flow_tuple)
            || entry.new_tuple.contains(flow_tuple)
    }

    let mut growing = std::collections::BTreeSet::new();
    for entry in after {
        if !matches(entry, flow_tuple) {
            continue;
        }
        let grew = before.iter().any(|old| {
            matches(old, flow_tuple)
                && old.destination == entry.destination
                && old.original_tuple == entry.original_tuple
                && old.new_tuple == entry.new_tuple
                && entry.packets > old.packets
                && entry.bytes > old.bytes
        });
        if grew {
            growing.insert((
                entry.original_tuple.as_str(),
                entry.new_tuple.as_str(),
                entry.destination.as_str(),
            ));
        }
    }
    growing.len() >= 2
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Measurement {
    pub cpu_seconds_per_gib: f64,
    pub throughput_mbps: f64,
    pub lan_tcp_p95_ms: f64,
    pub rpm: Option<f64>,
    pub be_interactive_p95_ms: Option<f64>,
    pub local_syn_wmm_enabled: bool,
    pub uses_ct_bytes: bool,
    pub nf_conntrack_acct: Option<bool>,
    pub wed_resets: u32,
    pub oom_errors: u32,
    pub bidirectional_ppe_growth: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Gates {
    pub min_cpu_reduction_percent: f64,
    pub max_throughput_drop_percent: f64,
    pub max_rpm_drop_percent: f64,
    pub max_interactive_p95_slack_ms: f64,
    pub max_interactive_p95_relative_slack_percent: f64,
    pub require_bidirectional_ppe: bool,
}

impl Default for Gates {
    fn default() -> Self {
        Self {
            min_cpu_reduction_percent: 70.0,
            max_throughput_drop_percent: 5.0,
            max_rpm_drop_percent: 5.0,
            max_interactive_p95_slack_ms: 2.0,
            max_interactive_p95_relative_slack_percent: 10.0,
            require_bidirectional_ppe: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GateVerdict {
    pub pass: bool,
    pub failures: Vec<String>,
}

pub fn evaluate_candidate(
    baseline: Measurement,
    candidate: Measurement,
    gates: Gates,
) -> GateVerdict {
    let mut failures = Vec::new();
    if candidate.uses_ct_bytes && candidate.nf_conntrack_acct != Some(true) {
        failures.push("ct bytes policy requires net.netfilter.nf_conntrack_acct=1".to_owned());
    }
    let cpu_reduction = if baseline.cpu_seconds_per_gib > 0.0 {
        (baseline.cpu_seconds_per_gib - candidate.cpu_seconds_per_gib) * 100.0
            / baseline.cpu_seconds_per_gib
    } else {
        0.0
    };
    if cpu_reduction < gates.min_cpu_reduction_percent {
        failures.push(format!(
            "same-throughput CPU/GiB reduction {cpu_reduction:.2}% is below SFO gate {:.2}%",
            gates.min_cpu_reduction_percent
        ));
    }
    let throughput_drop = if baseline.throughput_mbps > 0.0 {
        (baseline.throughput_mbps - candidate.throughput_mbps) * 100.0 / baseline.throughput_mbps
    } else {
        0.0
    };
    if throughput_drop > gates.max_throughput_drop_percent {
        failures.push(format!(
            "throughput drop {throughput_drop:.2}% exceeds {:.2}%",
            gates.max_throughput_drop_percent
        ));
    }
    if let (Some(base), Some(candidate_rpm)) = (baseline.rpm, candidate.rpm) {
        let drop = if base > 0.0 {
            (base - candidate_rpm) * 100.0 / base
        } else {
            0.0
        };
        if drop > gates.max_rpm_drop_percent {
            failures.push(format!(
                "RPM drop {drop:.2}% exceeds {:.2}%",
                gates.max_rpm_drop_percent
            ));
        }
    } else {
        failures.push("missing primary metric rpm (baseline and candidate required)".to_owned());
    }
    if let (Some(base), Some(candidate_p95)) = (
        baseline.be_interactive_p95_ms,
        candidate.be_interactive_p95_ms,
    ) {
        let allowed = base
            + gates
                .max_interactive_p95_slack_ms
                .max(base * gates.max_interactive_p95_relative_slack_percent / 100.0);
        if candidate_p95 > allowed {
            failures.push(format!(
                "unmarked BE interactive p95 {candidate_p95:.3}ms exceeds allowance {allowed:.3}ms"
            ));
        }
    } else {
        failures.push(
            "missing primary metric be_interactive_p95_ms (baseline and candidate required)"
                .to_owned(),
        );
    }
    if candidate.wed_resets != 0 {
        failures.push(format!("{} WED resets observed", candidate.wed_resets));
    }
    if candidate.oom_errors != 0 {
        failures.push(format!("{} OOM errors observed", candidate.oom_errors));
    }
    if gates.require_bidirectional_ppe && !candidate.bidirectional_ppe_growth {
        failures.push("bidirectional PPE BIND counters did not grow".to_owned());
    }
    GateVerdict {
        pass: failures.is_empty(),
        failures,
    }
}

pub fn pareto_frontier(candidates: &[Measurement]) -> Vec<Measurement> {
    let mut frontier = Vec::new();
    'outer: for (index, candidate) in candidates.iter().enumerate() {
        for (other_index, other) in candidates.iter().enumerate() {
            if index != other_index
                && other.cpu_seconds_per_gib <= candidate.cpu_seconds_per_gib
                && other.throughput_mbps >= candidate.throughput_mbps
                && other.lan_tcp_p95_ms <= candidate.lan_tcp_p95_ms
                && (other.cpu_seconds_per_gib < candidate.cpu_seconds_per_gib
                    || other.throughput_mbps > candidate.throughput_mbps
                    || other.lan_tcp_p95_ms < candidate.lan_tcp_p95_ms)
            {
                continue 'outer;
            }
        }
        frontier.push(*candidate);
    }
    frontier
}

fn number(value: &Value, key: &str) -> Option<f64> {
    value.get(key)?.as_f64()
}

fn measurement(value: &Value) -> Option<Measurement> {
    Some(Measurement {
        cpu_seconds_per_gib: number(value, "cpu_seconds_per_gib")?,
        throughput_mbps: number(value, "throughput_mbps")?,
        lan_tcp_p95_ms: number(value, "lan_tcp_p95_ms")?,
        rpm: number(value, "rpm"),
        be_interactive_p95_ms: number(value, "be_interactive_p95_ms"),
        local_syn_wmm_enabled: value
            .get("local_syn_wmm_enabled")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        uses_ct_bytes: value
            .get("uses_ct_bytes")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        nf_conntrack_acct: value.get("nf_conntrack_acct").and_then(Value::as_bool),
        wed_resets: number(value, "wed_resets")? as u32,
        oom_errors: number(value, "oom_errors")? as u32,
        bidirectional_ppe_growth: value
            .get("bidirectional_ppe_growth")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    })
}

fn measurement_json(measurement: Measurement) -> Value {
    json!({
        "cpu_seconds_per_gib": measurement.cpu_seconds_per_gib,
        "throughput_mbps": measurement.throughput_mbps,
        "lan_tcp_p95_ms": measurement.lan_tcp_p95_ms,
        "rpm": measurement.rpm,
        "be_interactive_p95_ms": measurement.be_interactive_p95_ms,
        "local_syn_wmm_enabled": measurement.local_syn_wmm_enabled,
        "uses_ct_bytes": measurement.uses_ct_bytes,
        "nf_conntrack_acct": measurement.nf_conntrack_acct,
        "wed_resets": measurement.wed_resets,
        "oom_errors": measurement.oom_errors,
        "bidirectional_ppe_growth": measurement.bidirectional_ppe_growth,
    })
}

fn optional_string<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

pub fn expected_tokens_for_delay(
    throughput_mbps: f64,
    added_latency_ms: f64,
    avg_frame_bytes: f64,
) -> f64 {
    throughput_mbps.max(0.0) * 1_000_000.0 * added_latency_ms.max(0.0)
        / 1000.0
        / (avg_frame_bytes.max(1.0) * 8.0)
}

fn telemetry_summary(input: &Value) -> Option<Value> {
    let telemetry = input.get("telemetry").unwrap_or(input);
    let mut output = Map::new();

    if let (Some(before), Some(after)) = (
        optional_string(telemetry, "proc_stat_before"),
        optional_string(telemetry, "proc_stat_after"),
    ) {
        let delta = parse_proc_stat_cpu(before, after);
        output.insert(
            "cpu".to_owned(),
            json!({
                "busy_percent": delta.busy_percent,
                "per_cpu_busy_percent": delta.per_cpu_busy_percent,
                "busy_cpu_seconds": delta.busy_cpu_seconds,
            }),
        );
    }
    if let Some(text) = optional_string(telemetry, "wed_red_watermark") {
        if let Some(status) = parse_wed_red_watermark(text) {
            output.insert(
                "wed_red_watermark".to_owned(),
                json!({
                    "wed_active": status.wed_active,
                    "hw_token_size": status.hw_token_size,
                    "high_mark": status.high_mark,
                    "low_mark": status.low_mark,
                    "default_high_mark": status.default_high_mark,
                    "default_low_mark": status.default_low_mark,
                }),
            );
        }
    }
    if let Some(text) = optional_string(telemetry, "wed_txinfo") {
        let info = parse_wed_txinfo(text);
        output.insert(
            "wed_txinfo".to_owned(),
            json!({
                "tx_bm_free": info.tx_bm_free,
                "tx_bm_total": info.tx_bm_total,
                "tx_bm_used": info.tx_bm_used,
                "wdma_tx_packets": info.wdma_tx_packets,
                "wdma_rx_packets": info.wdma_rx_packets,
            }),
        );
    }
    if let Some(acct) = telemetry.get("nf_conntrack_acct").and_then(Value::as_bool) {
        output.insert("nf_conntrack_acct".to_owned(), json!(acct));
    }
    if let (Some(wed_text), Some(throughput), Some(delay)) = (
        optional_string(telemetry, "wed_txinfo"),
        telemetry.get("throughput_mbps").and_then(Value::as_f64),
        telemetry.get("added_latency_ms").and_then(Value::as_f64),
    ) {
        let frame_bytes = telemetry
            .get("avg_frame_bytes")
            .and_then(Value::as_f64)
            .unwrap_or(1500.0);
        let txinfo = parse_wed_txinfo(wed_text);
        output.insert(
            "token_model_check".to_owned(),
            json!({
                "expected_tokens": expected_tokens_for_delay(throughput, delay, frame_bytes),
                "observed_tx_bm_used": txinfo.tx_bm_used,
                "avg_frame_bytes": frame_bytes,
            }),
        );
    }
    if let Some(text) = optional_string(telemetry, "mt7915_hw_queues") {
        let queues = parse_mt7915_hw_queues(text);
        output.insert(
            "mt7915_hw_queues".to_owned(),
            json!({
                "max_per_sta_queued": queues.max_per_sta_queued,
                "total_queued": queues.total_queued,
            }),
        );
    }
    if let (Some(before), Some(after)) = (
        optional_string(telemetry, "ppe_bind_before"),
        optional_string(telemetry, "ppe_bind_after"),
    ) {
        let before = parse_ppe_bind(before);
        let after = parse_ppe_bind(after);
        let flow_tuple = optional_string(telemetry, "flow_tuple").unwrap_or("");
        output.insert(
            "ppe_bind".to_owned(),
            json!({
                "entries_before": before.len(),
                "entries_after": after.len(),
                "flow_tuple": flow_tuple,
                "bidirectional_growth": verify_bidirectional_offload(&before, &after, flow_tuple),
            }),
        );
    }

    (!output.is_empty()).then_some(Value::Object(output))
}

pub fn evaluate_json(text: &str) -> util::Result<Value> {
    let input: Value = serde_json::from_str(text)?;
    let baseline_value = input
        .get("baseline")
        .ok_or_else(|| util::Error::new("missing baseline"))?;
    let baseline = measurement(baseline_value)
        .ok_or_else(|| util::Error::new("invalid baseline measurement"))?;
    let gates = Gates::default();
    let mut results = Vec::new();
    let mut names = Vec::new();
    let mut measurements = Vec::new();
    let mut passing = Vec::new();
    for candidate_value in input
        .get("candidates")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
    {
        let name = candidate_value
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("candidate")
            .to_owned();
        let Some(candidate) = measurement(&candidate_value) else {
            continue;
        };
        let verdict = evaluate_candidate(baseline, candidate, gates);
        names.push(name.clone());
        measurements.push(candidate);
        if verdict.pass {
            passing.push(candidate);
        }
        results.push(json!({
            "name": name,
            "pass": verdict.pass,
            "failures": verdict.failures,
        }));
    }
    let frontier_input = if passing.is_empty() {
        &measurements
    } else {
        &passing
    };
    let pareto_frontier: Vec<Value> = pareto_frontier(frontier_input)
        .into_iter()
        .map(|candidate| {
            let mut value = measurement_json(candidate);
            if let Some(index) = measurements.iter().position(|item| *item == candidate) {
                value["name"] = json!(names[index]);
            }
            value
        })
        .collect();
    let mut output = json!({
        "results": results,
        "pareto_frontier": pareto_frontier,
    });
    if let Some(telemetry) = telemetry_summary(&input) {
        output["telemetry"] = telemetry;
    }
    Ok(output)
}

pub fn analyze_json(text: &str) -> util::Result<Value> {
    let input: Value = serde_json::from_str(text)?;
    if input.get("baseline").is_some() {
        return evaluate_json(text);
    }
    let mut output = Map::new();
    if let Some(telemetry) = telemetry_summary(&input) {
        output.insert("telemetry".to_owned(), telemetry);
    }
    Ok(Value::Object(output))
}

pub fn main(args: &[String]) -> util::Result<i32> {
    let Some((mode, rest)) = args.split_first() else {
        bail!("usage: owrt-tools wed-profile analyze INPUT.json [--output OUT.json] | evaluate RUNS.json [--output OUT.json]");
    };
    let Some((input, mut rest)) = rest.split_first() else {
        bail!("missing input JSON");
    };
    if !matches!(mode.as_str(), "analyze" | "evaluate") {
        bail!("unknown wed-profile mode {mode:?}");
    }
    let mut output = None;
    while let Some(flag) = rest.first() {
        if flag != "--output" {
            bail!("unknown wed-profile argument {flag:?}");
        }
        let Some(path) = rest.get(1) else {
            bail!("--output requires a path");
        };
        output = Some(path.clone());
        rest = rest.get(2..).unwrap_or(&[]);
    }
    let input_path = Path::new(input);
    let text = if input_path.is_dir() {
        let mut merged = Map::new();
        for entry in fs::read_dir(input_path)? {
            let path = entry?.path();
            if path.extension().is_some_and(|ext| ext == "json") {
                let value: Value = serde_json::from_str(&fs::read_to_string(&path)?)?;
                if let Value::Object(object) = value {
                    merged.extend(object);
                }
            }
        }
        serde_json::to_string(&Value::Object(merged))?
    } else {
        fs::read_to_string(input_path)?
    };
    let result = if mode == "analyze" {
        analyze_json(&text)?
    } else {
        evaluate_json(&text)?
    };
    let rendered = serde_json::to_string_pretty(&result)?;
    if let Some(output) = output {
        fs::write(&output, rendered + "\n")?;
    } else {
        println!("{rendered}");
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proc_stat_delta_is_per_cpu_and_busy_seconds() {
        let before = "cpu  100 0 100 800 0 0 0 0 0 0\ncpu0 50 0 50 400 0 0 0 0 0 0\ncpu1 50 0 50 400 0 0 0 0 0 0\n";
        let after = "cpu  200 0 200 1600 0 0 0 0 0 0\ncpu0 120 0 120 760 0 0 0 0 0 0\ncpu1 80 0 80 840 0 0 0 0 0 0\n";
        let delta = parse_proc_stat_cpu(before, after);
        assert_eq!(delta.busy_cpu_seconds, 2.0);
        assert!((delta.busy_percent - 20.0).abs() < 0.001);
        assert!((delta.per_cpu_busy_percent["cpu0"] - 28.0).abs() < 0.001);
        assert!((delta.per_cpu_busy_percent["cpu1"] - 12.0).abs() < 0.001);
    }

    #[test]
    fn parses_debugfs_watermark() {
        let status = parse_wed_red_watermark(
            "wed_active=1\nhw_token_size=4096\nhigh_mark=1024\nlow_mark=512\ndefault_high_mark=3840\ndefault_low_mark=2304\n",
        )
        .unwrap();
        assert!(status.wed_active);
        assert_eq!(status.high_mark, 1024);
        assert_eq!(status.default_low_mark, 2304);
    }

    #[test]
    fn parses_txinfo_and_hw_queues() {
        let info = parse_wed_txinfo(
            "TX_BM: free=3800 total=4096 used=296\nWDMA TX packets=12345\nWDMA RX packets=23456\n",
        );
        assert_eq!(info.tx_bm_free, Some(3800));
        assert_eq!(info.tx_bm_used, Some(296));
        assert_eq!(info.wdma_tx_packets, Some(12345));
        let queues = parse_mt7915_hw_queues(
            "STA aa:bb wcid 1: AC_BK queued:2 AC_BE queued:17\nSTA cc:dd wcid 2: AC_VI queued:9\n",
        );
        assert_eq!(queues.max_per_sta_queued, 17);
        assert_eq!(queues.total_queued, 28);
    }

    #[test]
    fn parses_ppe_bind_and_verifies_counter_growth() {
        let forward_before = "BND orig=192.168.1.10:52000->192.168.1.1:443 new=10.0.0.2:443->192.168.1.10:52000 WDMA0 packets=100 bytes=150000\n";
        let reverse_before = "BND orig=10.0.0.2:443->192.168.1.10:52000 new=192.168.1.1:443->192.168.1.10:52000 GDM1 packets=50 bytes=70000\n";
        let forward_after =
            forward_before.replace("packets=100 bytes=150000", "packets=180 bytes=270000");
        let reverse_after =
            reverse_before.replace("packets=50 bytes=70000", "packets=90 bytes=130000");
        let before = parse_ppe_bind(&(forward_before.to_owned() + reverse_before));
        assert!(verify_bidirectional_offload(
            &before,
            &parse_ppe_bind(&(forward_after.clone() + &reverse_after)),
            "192.168.1.10:52000"
        ));
        assert!(!verify_bidirectional_offload(
            &before,
            &parse_ppe_bind(&(forward_after + reverse_before)),
            "192.168.1.10:52000"
        ));
    }

    #[test]
    fn gates_and_pareto_are_exact() {
        let baseline = Measurement {
            cpu_seconds_per_gib: 20.0,
            throughput_mbps: 500.0,
            lan_tcp_p95_ms: 20.0,
            rpm: Some(1000.0),
            be_interactive_p95_ms: Some(25.0),
            local_syn_wmm_enabled: false,
            uses_ct_bytes: true,
            nf_conntrack_acct: Some(true),
            wed_resets: 0,
            oom_errors: 0,
            bidirectional_ppe_growth: true,
        };
        let passing = Measurement {
            cpu_seconds_per_gib: 5.9,
            throughput_mbps: 490.0,
            lan_tcp_p95_ms: 21.9,
            rpm: Some(960.0),
            be_interactive_p95_ms: Some(26.0),
            ..baseline
        };
        assert!(evaluate_candidate(baseline, passing, Gates::default()).pass);
        let high_cpu = Measurement {
            cpu_seconds_per_gib: 7.0,
            ..passing
        };
        assert!(!evaluate_candidate(baseline, high_cpu, Gates::default()).pass);
        let low_rpm = Measurement {
            rpm: Some(940.0),
            ..passing
        };
        assert!(!evaluate_candidate(baseline, low_rpm, Gates::default()).pass);
        let high_be = Measurement {
            be_interactive_p95_ms: Some(28.0),
            ..passing
        };
        assert!(!evaluate_candidate(baseline, high_be, Gates::default()).pass);
        let no_acct = Measurement {
            nf_conntrack_acct: Some(false),
            ..passing
        };
        assert!(!evaluate_candidate(baseline, no_acct, Gates::default()).pass);
        let missing_rpm = Measurement {
            rpm: None,
            lan_tcp_p95_ms: baseline.lan_tcp_p95_ms,
            ..passing
        };
        let verdict = evaluate_candidate(baseline, missing_rpm, Gates::default());
        assert!(verdict
            .failures
            .iter()
            .any(|f| f.contains("missing primary metric rpm")));
        let missing_be = Measurement {
            be_interactive_p95_ms: None,
            lan_tcp_p95_ms: baseline.lan_tcp_p95_ms,
            ..passing
        };
        let verdict = evaluate_candidate(baseline, missing_be, Gates::default());
        assert!(verdict
            .failures
            .iter()
            .any(|f| f.contains("missing primary metric be_interactive_p95_ms")));
        let local_boost = Measurement {
            local_syn_wmm_enabled: true,
            ..passing
        };
        assert!(evaluate_candidate(baseline, local_boost, Gates::default()).pass);
        assert_eq!(pareto_frontier(&[passing, high_cpu]), vec![passing]);
        assert_eq!(
            expected_tokens_for_delay(500.0, 50.0, 1500.0),
            2083.3333333333335
        );
    }
}
