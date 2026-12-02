pub mod otp;
pub mod resolver;
mod types;
pub mod vault;

pub use crate::http::errors::UnresolvedVariable;
pub use resolver::{VarsEnvEntry, assert_no_references, build_vars_env, php_array, resolve, resolve_variable};
