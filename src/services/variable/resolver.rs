use std::collections::HashMap;
use std::sync::LazyLock;

use indexmap::IndexMap;
use laravel::db::{self, col};
use regex::{Captures, Regex};
use serde::Serialize;
use serde_json::{Map, Value};

use crate::http::errors::UnresolvedVariable;
use crate::models::{User, UserVariable};
use crate::proprietary::authorization::AuthorizationContext;
use crate::proprietary::authorization::visibility::{SharedColumns, shared_use};
use crate::proprietary::services::feature_flags;
use crate::proprietary::services::integration::vault::values::php_json;
use crate::services::variable::types::TypeResolvers;
use crate::support::coerce;

static REFERENCE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\$\{vars\.([^}]+)\}").expect("valid variable reference pattern"));
static WHOLE_REFERENCE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\$\{vars\.([^}]+)\}\n?$").expect("valid variable reference pattern"));

const STRUCTURED_TYPES: [&str; 3] = ["object", "array", "json"];

/// What the runtime receives for one variable in `$vars`.
#[derive(Clone, Debug, Serialize)]
pub struct VarsEnvEntry {
    pub value: Option<String>,
    pub vault_field_type: Option<String>,
    pub label: String,
    pub is_secret: bool,
}

impl UserVariable {
    /// Whether the variable yields a time-based one-time password, from a local seed or a vault
    /// OTP field. Such values must be computed when used, never ahead of time.
    pub fn is_totp(&self) -> bool {
        self.kind == "otp" || (self.kind == "vault" && self.vault_field_type.as_deref() == Some("OTP"))
    }
}

/// Replaces every `${vars.KEY}` reference in `input` with the variables `user_id` may use (or
/// every variable of the workspace with `all_access`). A string that is exactly one reference
/// takes the variable's value as is; references inside longer strings are stringified. Fails with
/// [`UnresolvedVariable`] for unknown keys. The secret values that `input` references are added
/// to `secret_values` when given.
pub async fn resolve(
    input: &Value,
    user_id: Option<&str>,
    workspace_id: &str,
    secret_values: Option<&mut Vec<String>>,
    all_access: bool,
) -> laravel::Result<Value> {
    if !all_access && !feature_flags::enabled("variables_enabled").await? {
        return Ok(input.clone());
    }

    let variables = usable_variables(user_id, workspace_id, all_access).await?;
    let mut types = TypeResolvers::default();

    let mut scalars: HashMap<String, Value> = HashMap::new();
    let mut secrets: HashMap<String, Vec<String>> = HashMap::new();
    for variable in &variables {
        if TypeResolvers::supports(&variable.kind) {
            // TOTP values stay references in run inputs: a code resolved now would expire during
            // the run.
            let is_totp = variable.is_totp();
            let resolved = if is_totp {
                Some(variable.id.clone())
            } else {
                types.resolve_value(variable, workspace_id).await?
            };
            if let Some(resolved) = resolved {
                if !is_totp && TypeResolvers::is_secret(&variable.kind) {
                    secrets.insert(variable.id.clone(), vec![resolved.clone()]);
                }
                scalars.insert(variable.id.clone(), Value::String(resolved));
            }
        } else if !STRUCTURED_TYPES.contains(&variable.kind.as_str()) {
            let value: &str = &variable.value;
            scalars.insert(variable.id.clone(), Value::String(value.to_owned()));
            if variable.kind == "secret" && !value.is_empty() {
                secrets.insert(variable.id.clone(), vec![value.to_owned()]);
            }
        }
    }

    let mut flat = scalars.clone();
    for variable in &variables {
        if !STRUCTURED_TYPES.contains(&variable.kind.as_str()) {
            continue;
        }

        let value: &str = &variable.value;
        let mut dependencies = Vec::new();
        for reference in string_references(value) {
            dependencies.extend(secrets.get(reference_root(&reference)).cloned().unwrap_or_default());
        }
        secrets.insert(variable.id.clone(), unique(dependencies));

        let resolved_json = replace_references(value, &scalars)?;
        match serde_json::from_str::<Value>(&resolved_json) {
            Ok(decoded) if coerce::is_array(&decoded) => {
                let decoded = php_array(decoded);
                flatten(&decoded, &variable.id, &mut flat);
                flat.insert(variable.id.clone(), decoded);
            }
            _ => {
                flat.insert(variable.id.clone(), Value::String(resolved_json));
            }
        }
    }

    if let Some(secret_values) = secret_values {
        for reference in variable_references(input) {
            secret_values.extend(secrets.get(reference_root(&reference)).cloned().unwrap_or_default());
        }
        *secret_values = unique(std::mem::take(secret_values));
    }

    resolve_recursive(input, &flat)
}

/// The `$vars` environment of a run: every usable variable by ID, with secrets flagged.
pub async fn build_vars_env(
    user_id: Option<&str>,
    workspace_id: &str,
    all_access: bool,
) -> laravel::Result<IndexMap<String, VarsEnvEntry>> {
    if !all_access && !feature_flags::enabled("variables_enabled").await? {
        return Ok(IndexMap::new());
    }

    let mut types = TypeResolvers::default();
    let mut env = IndexMap::new();
    for variable in usable_variables(user_id, workspace_id, all_access).await? {
        let (value, vault_field_type) = types.env_entry(&variable, workspace_id).await?;
        env.insert(
            variable.id.clone(),
            VarsEnvEntry {
                value,
                vault_field_type,
                label: variable.key.clone(),
                is_secret: variable.kind == "secret" || TypeResolvers::is_secret(&variable.kind),
            },
        );
    }

    Ok(env)
}

/// Fails with [`UnresolvedVariable`] on the first `${vars.KEY}` reference left in `input`.
pub fn assert_no_references(input: &Value) -> laravel::Result<()> {
    let mut unresolved = None;
    walk_strings(input, &mut |value| {
        if unresolved.is_none() {
            unresolved = REFERENCE.captures(value).map(|captures| captures[1].to_owned());
        }
    });

    match unresolved {
        Some(key) => Err(UnresolvedVariable { key }.into()),
        None => Ok(()),
    }
}

/// The current value of an `otp` or `vault` variable; `None` for other types.
pub async fn resolve_variable(variable: &UserVariable, workspace_id: &str) -> laravel::Result<Option<String>> {
    if variable.stale || !feature_flags::enabled("variables_enabled").await? {
        return Ok(None);
    }

    if !TypeResolvers::supports(&variable.kind) {
        return Ok(None);
    }

    TypeResolvers::default().resolve_value(variable, workspace_id).await
}

async fn usable_variables(
    user_id: Option<&str>,
    workspace_id: &str,
    all_access: bool,
) -> laravel::Result<Vec<UserVariable>> {
    let query = UserVariable::query().filter(UserVariable::stale.eq(false));
    if all_access {
        return query.filter(UserVariable::workspace_id.eq(workspace_id)).get().await;
    }

    let Some(user_id) = user_id else {
        return Ok(Vec::new());
    };
    let Some(user) = User::query().filter(User::id.eq(user_id)).first().await? else {
        return Ok(Vec::new());
    };

    let context = AuthorizationContext::for_workspace(&user, workspace_id).await?;
    let usable_integration = db::exists(
        db::table("integrations")
            .filter(col("integrations.id").eq(col("user_variables.vault_integration_id")))
            .filter(shared_use(&context, &SharedColumns::of("integrations"))),
    );

    query
        .filter(shared_use(&context, &SharedColumns::of("user_variables")))
        .filter(db::any([
            col("user_variables.vault_integration_id").is_null(),
            usable_integration,
        ]))
        .get()
        .await
}

fn resolve_recursive(data: &Value, variables: &HashMap<String, Value>) -> laravel::Result<Value> {
    match data {
        Value::String(text) => {
            if let Some(captures) = WHOLE_REFERENCE.captures(text) {
                return lookup(&captures[1], variables).cloned();
            }

            Ok(Value::String(replace_references(text, variables)?))
        }
        Value::Array(items) => items
            .iter()
            .map(|item| resolve_recursive(item, variables))
            .collect::<laravel::Result<Vec<_>>>()
            .map(Value::Array),
        Value::Object(map) => {
            let mut resolved = Map::with_capacity(map.len());
            for (key, value) in map {
                resolved.insert(key.clone(), resolve_recursive(value, variables)?);
            }

            Ok(Value::Object(resolved))
        }
        other => Ok(other.clone()),
    }
}

fn replace_references(text: &str, variables: &HashMap<String, Value>) -> laravel::Result<String> {
    let mut output = String::with_capacity(text.len());
    let mut last = 0;
    for captures in REFERENCE.captures_iter(text) {
        let whole = captures.get(0).expect("the whole match");
        output.push_str(&text[last..whole.start()]);
        output.push_str(&stringify(lookup(reference_of(&captures), variables)?));
        last = whole.end();
    }
    output.push_str(&text[last..]);

    Ok(output)
}

fn reference_of<'t>(captures: &Captures<'t>) -> &'t str {
    captures.get(1).map_or("", |reference| reference.as_str())
}

fn lookup<'v>(key: &str, variables: &'v HashMap<String, Value>) -> laravel::Result<&'v Value> {
    variables
        .get(key)
        .ok_or_else(|| UnresolvedVariable { key: key.to_owned() }.into())
}

fn stringify(value: &Value) -> String {
    match value {
        Value::Array(_) | Value::Object(_) => php_json(value),
        Value::Null => String::new(),
        scalar => coerce::scalar_string(scalar).unwrap_or_default(),
    }
}

fn flatten(data: &Value, prefix: &str, flat: &mut HashMap<String, Value>) {
    for (key, value) in coerce::array_entries(data) {
        let full_key = format!("{prefix}.{key}");
        flat.insert(full_key.clone(), value.clone());
        if coerce::is_array(value) {
            flatten(value, &full_key, flat);
        }
    }
}

/// Decoded JSON as an associative PHP array: objects keyed `0..n` in order, the empty one
/// included, become lists.
pub fn php_array(value: Value) -> Value {
    match value {
        Value::Object(map) if map.keys().enumerate().all(|(index, key)| *key == index.to_string()) => {
            Value::Array(map.into_iter().map(|(_, item)| php_array(item)).collect())
        }
        Value::Object(map) => Value::Object(map.into_iter().map(|(key, item)| (key, php_array(item))).collect()),
        Value::Array(items) => Value::Array(items.into_iter().map(php_array).collect()),
        other => other,
    }
}

fn variable_references(value: &Value) -> Vec<String> {
    let mut references = Vec::new();
    walk_strings(value, &mut |text| references.extend(string_references(text)));

    unique(references)
}

fn string_references(text: &str) -> Vec<String> {
    unique(
        REFERENCE
            .captures_iter(text)
            .map(|captures| reference_of(&captures).to_owned())
            .collect(),
    )
}

fn reference_root(reference: &str) -> &str {
    reference.split_once('.').map_or(reference, |(root, _)| root)
}

fn walk_strings(data: &Value, callback: &mut impl FnMut(&str)) {
    match data {
        Value::String(text) => callback(text),
        Value::Array(items) => items.iter().for_each(|item| walk_strings(item, callback)),
        Value::Object(map) => map.values().for_each(|item| walk_strings(item, callback)),
        _ => {}
    }
}

fn unique(values: Vec<String>) -> Vec<String> {
    let mut unique = Vec::with_capacity(values.len());
    for value in values {
        if !unique.contains(&value) {
            unique.push(value);
        }
    }

    unique
}
