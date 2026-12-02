use laravel::prelude::*;
use laravel::process::{Process, ProcessTimedOut};
use laravel::validation::InvalidInput;
use serde_json::{Value, json};

/// Compiles a nodal graph to JavaScript with the bundled Node compiler. `context` is `flow` or
/// `function`.
pub async fn compile(graph: &Value, context: &str, function_arguments: &[String]) -> laravel::Result<String> {
    if !matches!(context, "flow" | "function") {
        return Err(invalid("The nodal graph context is invalid."));
    }

    let executable = laravel::config()
        .app
        .base_path
        .join("bootstrap/nodal-compiler/compiler.mjs");
    if !executable.is_file() {
        return Err(invalid("The server nodal compiler is not available."));
    }

    let payload = serde_json::to_string(&json!({
        "graph": graph,
        "context": context,
        "functionArguments": function_arguments,
    }))?;
    let result = match Process::new(["node".to_owned(), executable.to_string_lossy().into_owned()])
        .timeout(15.seconds())
        .input(payload)
        .run()
        .await
    {
        Ok(result) => result,
        Err(error) if error.downcast_ref::<ProcessTimedOut>().is_some() => {
            return Err(invalid("Nodal graph compilation timed out."));
        }
        Err(error) => return Err(error),
    };

    let decoded: Option<Value> = serde_json::from_str(&result.output()).ok();
    if result.successful()
        && let Some(code) = decoded
            .as_ref()
            .and_then(|decoded| decoded.get("code"))
            .and_then(Value::as_str)
    {
        return Ok(code.to_owned());
    }

    let message = decoded
        .as_ref()
        .and_then(|decoded| decoded.get("error"))
        .and_then(Value::as_str)
        .map(str::to_owned)
        .unwrap_or_else(|| result.error_output().trim().to_owned());

    Err(invalid(if message.is_empty() {
        "The nodal graph could not be compiled."
    } else {
        &message
    }))
}

fn invalid(message: &str) -> laravel::Error {
    InvalidInput::new().with("nodal_graph", message).into()
}
