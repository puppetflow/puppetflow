// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use serde_json::{Value, json};

#[derive(Clone, Debug)]
pub struct ProductionRunDecision {
    pub is_production: bool,
    pub score: i64,
    pub production_mode: bool,
    pub ruleset: &'static str,
    pub reasons: Vec<&'static str>,
    pub is_manual: bool,
}

impl ProductionRunDecision {
    pub fn initial_audit(&self) -> Option<Value> {
        if !self.is_manual {
            return None;
        }

        Some(json!({
            "ruleset": self.ruleset,
            "score_at_dispatch": self.score,
            "score_before": self.score,
            "production_mode_at_dispatch": self.production_mode,
            "is_production": self.is_production,
            "dispatch_reasons": self.reasons,
            "evaluated": false,
        }))
    }
}
