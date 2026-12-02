use laravel::config::social::{Credentials, Social};
use laravel::config::{self, Env};

use crate::config::services::{SocialAuth, Socialite};

pub const PROVIDERS: [&str; 2] = ["google", "github"];

/// Google and GitHub read their OAuth clients from `SOCIALITE_{PROVIDER}_*`.
#[config::section]
fn social(env: &Env) -> Social {
    let mut social = Social::from_env(env);
    for provider in PROVIDERS {
        let prefix = format!("SOCIALITE_{}", provider.to_ascii_uppercase());
        if let Some(credentials) = Credentials::from_env(env, &prefix) {
            social.clients.insert(provider.to_owned(), credentials);
        }
    }

    social
}

/// Whether the login page offers the provider.
pub fn enabled(provider: &str) -> bool {
    let config = laravel::config();
    if !config.section::<SocialAuth>().enabled {
        return false;
    }

    let socialite = config.section::<Socialite>();
    match provider {
        "google" => socialite.google.enabled,
        "github" => socialite.github.enabled,
        _ => false,
    }
}
