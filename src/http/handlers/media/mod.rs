pub mod assets;
pub mod folders;
pub mod uploads;

use laravel::prelude::*;
use laravel::validation::Sometimes;

use crate::http::CurrentWorkspace;

fn current_workspace_id(request: &Request) -> String {
    request
        .extension::<CurrentWorkspace>()
        .map(|workspace| workspace.id.clone())
        .unwrap_or_default()
}

fn given<T>(value: Sometimes<T>) -> Option<T> {
    match value {
        Sometimes::Present(value) => Some(value),
        Sometimes::Missing => None,
    }
}

fn redirect_back(message: impl Into<String>) -> Response {
    crate::http::back_with_success(message).into_response()
}
