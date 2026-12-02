use laravel::prelude::*;
use laravel::process::{Process, ProcessTimedOut};
use laravel::validation::InvalidInput;

/// Checks a flow's JavaScript source with `scripts/validate-flow-code.mjs`.
pub async fn validate(code: &str) -> laravel::Result<()> {
    validate_source(code.to_owned(), false).await
}

/// Checks the syntax of a snippet body as the body of an async function taking `arguments`.
pub async fn validate_function_body(code: &str, arguments: &[String]) -> laravel::Result<()> {
    let parameters = arguments.join(", ");

    validate_source(format!("async function __snippet({parameters}) {{\n{code}\n}}"), true).await
}

async fn validate_source(code: String, syntax_only: bool) -> laravel::Result<()> {
    let script = laravel::config().app.base_path.join("scripts/validate-flow-code.mjs");
    let mut command = vec!["node".to_owned(), script.to_string_lossy().into_owned()];
    if syntax_only {
        command.push("--syntax-only".to_owned());
    }

    let result = match Process::new(command).timeout(5.seconds()).input(code).run().await {
        Ok(result) => result,
        Err(error) if error.downcast_ref::<ProcessTimedOut>().is_some() => {
            return Err(InvalidInput::new()
                .with("code", "JavaScript syntax validation timed out.")
                .into());
        }
        Err(error) => return Err(error),
    };

    if !result.successful() {
        let message = result.error_output().trim().to_owned();
        let message = if message.is_empty() {
            "The JavaScript source has invalid syntax.".to_owned()
        } else {
            message
        };

        return Err(InvalidInput::new().with("code", message).into());
    }

    Ok(())
}
