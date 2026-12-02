// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use std::sync::LazyLock;

use hmac::{Hmac, KeyInit, Mac};
use laravel::model::update;
use regex::Regex;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::models::{Flow, FlowRun};
use crate::proprietary::services::licensing::iso8601;
use crate::support::coerce;
use crate::support::json::php_float;

pub const RULESET_VERSION: &str = "manual-run-v1";

pub const ENTER_PRODUCTION_SCORE: i64 = 80;

pub const EXIT_PRODUCTION_SCORE: i64 = 55;

const MAX_RECENT_TRACES: usize = 5;

const MAX_TRACE_ACTIONS: usize = 64;

const IGNORED_ACTIONS: [&str; 5] = ["breakpoint", "legend", "log", "meta", "set"];

#[derive(Clone, Debug, PartialEq)]
struct Trace {
    signature: String,
    tokens: Vec<String>,
    code_fingerprint: Option<String>,
}

impl Trace {
    fn to_json(&self) -> Value {
        json!({
            "signature": self.signature,
            "tokens": self.tokens,
            "code_fingerprint": self.code_fingerprint,
        })
    }
}

/// Scores a terminal manual run. The caller must hold the run's transaction.
pub async fn score_terminal_run(run: &FlowRun) -> laravel::Result<Option<Value>> {
    if run.trigger_type != "manual" {
        return Ok(None);
    }

    let existing_audit = run.manual_run_score_audit.as_ref().cloned().filter(Value::is_object);
    if let Some(audit) = &existing_audit
        && audit.get("evaluated") == Some(&Value::Bool(true))
    {
        return Ok(Some(audit.clone()));
    }

    let Some(flow) = Flow::query()
        .filter(Flow::id.eq(&run.flow_id))
        .lock_for_update()
        .first()
        .await?
    else {
        return Err(laravel::Error::msg("Cannot score a run whose flow no longer exists."));
    };

    let (mut recent_traces, observed_runs) = normalized_state(flow.manual_run_score_state.as_ref());
    let trace = build_trace(run);
    let similarity = best_similarity(&trace, &recent_traces);
    let repetition_count = repetition_count(&trace.signature, &recent_traces);
    let meaningful_change = has_meaningful_behavior_change(&trace, &recent_traces);
    let (delta, reasons) = score_delta(
        run,
        similarity,
        repetition_count,
        !recent_traces.is_empty(),
        meaningful_change,
    );

    let score_before = i64::from(flow.manual_run_score).clamp(0, 100);
    let score_after = (score_before + delta).clamp(0, 100);
    let production_mode_before = flow.manual_run_production_mode;
    let behavior_changed = reasons.contains(&"strong_behavior_novelty") || reasons.contains(&"behavior_novelty");
    let production_mode_after = if production_mode_before && behavior_changed {
        false
    } else if production_mode_before {
        score_after >= EXIT_PRODUCTION_SCORE
    } else {
        score_after >= ENTER_PRODUCTION_SCORE
    };

    let started = run.running_at.is_some();
    if started {
        recent_traces.push(trace.clone());
        let overflow = recent_traces.len().saturating_sub(MAX_RECENT_TRACES);
        recent_traces.drain(..overflow);
    }
    let next_state = json!({
        "ruleset": RULESET_VERSION,
        "recent_traces": recent_traces.iter().map(Trace::to_json).collect::<Vec<_>>(),
        "observed_runs": observed_runs + i64::from(started),
    });

    update!(Flow::query().filter(Flow::id.eq(&flow.id)) {
        manual_run_score: score_after as i16,
        manual_run_production_mode: production_mode_after,
        manual_run_score_state: Some(next_state),
        manual_run_score_updated_at: Some(laravel::now()),
    })
    .await?;

    let similarity_rounded = (similarity * 10_000.0).round() / 10_000.0;
    let mut audit = match existing_audit {
        Some(Value::Object(map)) => map,
        _ => Map::new(),
    };
    for (key, value) in [
        ("ruleset", json!(RULESET_VERSION)),
        ("score_before", json!(score_before)),
        ("score_after", json!(score_after)),
        ("delta", json!(score_after - score_before)),
        ("similarity", php_float(similarity_rounded)),
        ("repetition_count", json!(repetition_count)),
        ("trace_signature", json!(trace.signature)),
        ("trace_action_count", json!(trace.tokens.len())),
        ("terminal_status", json!(run.status)),
        ("reasons", json!(reasons)),
        ("production_mode_before", json!(production_mode_before)),
        ("production_mode_after", json!(production_mode_after)),
        ("evaluated", json!(true)),
        ("evaluated_at", json!(iso8601(&laravel::now().timestamp()))),
    ] {
        audit.insert(key.to_owned(), value);
    }
    let audit = Value::Object(audit);

    update!(FlowRun::query().filter(FlowRun::id.eq(run.id)) {
        manual_run_score_audit: Some(audit.clone()),
    })
    .await?;

    tracing::debug!(
        workspace_id = %flow.workspace_id,
        flow_id = %flow.id,
        run_id = run.id,
        ruleset = RULESET_VERSION,
        score_before,
        score_after,
        delta = score_after - score_before,
        similarity = similarity_rounded,
        repetition_count,
        reasons = ?reasons,
        "manual_run_score_evaluated"
    );

    if production_mode_before != production_mode_after {
        tracing::info!(
            workspace_id = %flow.workspace_id,
            flow_id = %flow.id,
            run_id = run.id,
            ruleset = RULESET_VERSION,
            score_before,
            score_after,
            production_mode_before,
            production_mode_after,
            reasons = ?reasons,
            "manual_run_scoring_mode_changed"
        );
    }

    Ok(Some(audit))
}

fn normalized_state(raw: Option<&Value>) -> (Vec<Trace>, i64) {
    let state = raw.filter(|state| coerce::is_array(state));
    let raw_traces = state
        .and_then(|state| coerce::get(state, "recent_traces"))
        .and_then(coerce::array_values)
        .unwrap_or_default();
    let skip = raw_traces.len().saturating_sub(MAX_RECENT_TRACES);

    let traces = raw_traces
        .into_iter()
        .skip(skip)
        .filter(|raw| coerce::is_array(raw))
        .filter_map(|raw| {
            let signature = coerce::get_str(raw, "signature")?.to_owned();
            let tokens = coerce::get(raw, "tokens")
                .and_then(coerce::array_values)
                .unwrap_or_default()
                .into_iter()
                .filter_map(|token| token.as_str().map(str::to_owned))
                .take(MAX_TRACE_ACTIONS)
                .collect();
            let code_fingerprint = coerce::get_str(raw, "code_fingerprint").map(str::to_owned);

            Some(Trace {
                signature,
                tokens,
                code_fingerprint,
            })
        })
        .collect();
    let observed_runs = state
        .and_then(|state| coerce::get(state, "observed_runs"))
        .and_then(coerce::to_int)
        .unwrap_or(0)
        .max(0);

    (traces, observed_runs)
}

fn build_trace(run: &FlowRun) -> Trace {
    let mut tokens = Vec::new();

    if let Some(entries) = run.action_logs.as_ref().and_then(coerce::array_values) {
        for entry in entries {
            if !coerce::is_array(entry) {
                continue;
            }

            let Some(raw_action) =
                coerce::array_get(entry, "action").map_or(Some(String::new()), coerce::scalar_string)
            else {
                continue;
            };
            let action: String = raw_action
                .to_ascii_lowercase()
                .chars()
                .filter(|character| {
                    character.is_ascii_lowercase() || character.is_ascii_digit() || matches!(character, '_' | '-')
                })
                .collect();
            if action.is_empty() || IGNORED_ACTIONS.contains(&action.as_str()) {
                continue;
            }

            let raw_label = coerce::array_get(entry, "label")
                .and_then(coerce::scalar_string)
                .unwrap_or_default();
            let label = normalize_label(&raw_label);
            if label.is_empty() {
                tokens.push(action);
            } else {
                tokens.push(format!("{action}:{}", &hmac_hex(&label)[..16]));
            }

            if tokens.len() >= MAX_TRACE_ACTIONS {
                break;
            }
        }
    }

    let code_fingerprint = code_fingerprint(run.code_snapshot.as_deref());
    let signature_payload = if tokens.is_empty() {
        vec![format!("code:{}", code_fingerprint.as_deref().unwrap_or("empty"))]
    } else {
        tokens.clone()
    };

    Trace {
        signature: hex::encode(Sha256::digest(
            serde_json::to_string(&signature_payload).unwrap_or_default(),
        )),
        tokens,
        code_fingerprint,
    }
}

fn normalize_label(label: &str) -> Vec<u8> {
    static WHITESPACE: LazyLock<regex::bytes::Regex> =
        LazyLock::new(|| regex::bytes::Regex::new(r"(?-u)[\t\n\x0B\x0C\r ]+").expect("valid regex"));

    let lowered = coerce::trim(label).to_ascii_lowercase();
    let mut collapsed = WHITESPACE.replace_all(lowered.as_bytes(), &b" "[..]).into_owned();
    collapsed.truncate(500);

    collapsed
}

fn hmac_hex(label: &[u8]) -> String {
    let key = laravel::config()
        .app
        .key
        .clone()
        .filter(|key| !key.is_empty())
        .unwrap_or_else(|| "puppetflow-manual-run-score".to_owned());
    let mut mac = Hmac::<Sha256>::new_from_slice(key.as_bytes()).expect("HMAC accepts keys of any length");
    mac.update(label);

    hex::encode(mac.finalize().into_bytes())
}

fn code_fingerprint(code: Option<&str>) -> Option<String> {
    static RUNTIME_CALLS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?m)^\s*__nopRun(?:Line|NodeStart|NodeEnd)\(.*$").expect("valid regex"));
    static BLOCK_COMMENTS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)/\*.*?\*/").expect("valid regex"));
    static LINE_COMMENTS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^\s*//.*$").expect("valid regex"));
    static WHITESPACE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").expect("valid regex"));

    let code = code.filter(|code| !coerce::trim(code).is_empty())?;
    let normalized = RUNTIME_CALLS.replace_all(code, "");
    let normalized = BLOCK_COMMENTS.replace_all(&normalized, "");
    let normalized = LINE_COMMENTS.replace_all(&normalized, "");
    let normalized = WHITESPACE.replace_all(&normalized, "");

    Some(hex::encode(Sha256::digest(normalized.as_bytes())))
}

fn best_similarity(trace: &Trace, recent: &[Trace]) -> f64 {
    recent
        .iter()
        .map(|candidate| trace_similarity(trace, candidate))
        .fold(0.0, f64::max)
}

fn trace_similarity(left: &Trace, right: &Trace) -> f64 {
    if left.tokens.is_empty() || right.tokens.is_empty() {
        let same_code = left.tokens.is_empty()
            && right.tokens.is_empty()
            && left.code_fingerprint.is_some()
            && left.code_fingerprint.as_deref() == Some(right.code_fingerprint.as_deref().unwrap_or(""));

        return if same_code { 1.0 } else { 0.0 };
    }

    let action = |token: &String| token.split(':').next().unwrap_or_default().to_owned();
    let left_actions: Vec<String> = left.tokens.iter().map(action).collect();
    let right_actions: Vec<String> = right.tokens.iter().map(action).collect();
    let action_similarity = sequence_similarity(&left_actions, &right_actions);
    let token_similarity = sequence_similarity(&left.tokens, &right.tokens);
    let weighted = 0.75 * action_similarity + 0.25 * token_similarity;

    if action_similarity >= 0.95 {
        weighted.max(0.80)
    } else {
        weighted
    }
}

fn sequence_similarity(left: &[String], right: &[String]) -> f64 {
    if left.is_empty() || right.is_empty() {
        return if left.len() == right.len() { 1.0 } else { 0.0 };
    }

    let mut previous = vec![0usize; right.len() + 1];
    for left_token in left {
        let mut current = vec![0usize; right.len() + 1];
        for (index, right_token) in right.iter().enumerate() {
            current[index + 1] = if left_token == right_token {
                previous[index] + 1
            } else {
                previous[index + 1].max(current[index])
            };
        }
        previous = current;
    }

    (2 * previous[right.len()]) as f64 / (left.len() + right.len()) as f64
}

fn repetition_count(signature: &str, recent: &[Trace]) -> i64 {
    1 + recent.iter().filter(|trace| trace.signature == signature).count() as i64
}

fn has_meaningful_behavior_change(trace: &Trace, recent: &[Trace]) -> bool {
    let Some(fingerprint) = &trace.code_fingerprint else {
        return false;
    };
    if recent.is_empty() {
        return false;
    }

    !recent
        .iter()
        .any(|candidate| candidate.code_fingerprint.as_ref() == Some(fingerprint) || candidate.tokens == trace.tokens)
}

fn score_delta(
    run: &FlowRun,
    similarity: f64,
    repetition_count: i64,
    has_history: bool,
    meaningful_change: bool,
) -> (i64, Vec<&'static str>) {
    if run.running_at.is_none() {
        return (0, vec!["run_not_started"]);
    }
    if !has_history {
        return (0, vec!["first_observation"]);
    }
    if meaningful_change {
        return (-15, vec!["strong_behavior_novelty"]);
    }
    if run.status == "cancelled" && !run.action_logs.as_ref().is_some_and(coerce::truthy) {
        return (0, vec!["cancelled_without_trace"]);
    }

    let mut delta = 0;
    let mut reasons = Vec::new();
    if similarity >= 0.95 {
        delta += 6;
        reasons.push("high_trace_similarity");
    } else if similarity >= 0.80 {
        delta += 3;
        reasons.push("similar_trace");
    } else if similarity < 0.40 {
        delta -= 15;
        reasons.push("strong_behavior_novelty");
    } else if similarity < 0.60 {
        delta -= 12;
        reasons.push("behavior_novelty");
    } else {
        reasons.push("mixed_behavior_change");
    }

    if similarity >= 0.95 && repetition_count >= 4 {
        delta += 2.min(repetition_count - 3);
        reasons.push("repeated_signature");
    }

    if run.status == "success" && similarity >= 0.80 {
        delta += 1;
        reasons.push("repeated_success");
    }

    (delta.clamp(-15, 8), reasons)
}
