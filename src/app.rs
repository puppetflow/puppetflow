use std::process::ExitCode;

use http::header::CONTENT_TYPE;
use http::{Extensions, HeaderMap, StatusCode, Version};
use laravel::config::{Config, Section};
use laravel::foundation::ApplicationBuilder;
use laravel::http::MiddlewareConfig;
use laravel::http::layer;
use laravel::http::middleware::{LimitBody, LimitUploads, PreventRequestForgery, Timeout, TrimStrings};
use laravel::prelude::*;
use laravel::{Application, inertia, model};
use tower_http::compression::CompressionLayer;
use tower_http::compression::predicate::{Predicate, SizeAbove};

use crate::config::puppetflow::Puppetflow;
use crate::http::errors;
use crate::http::middleware::{
    HandleInertiaRequests, add_security_headers, authenticate_safe_mode_user, ensure_active_sso_session,
    ensure_valid_license, keep_fragment_redirects, name_missing_bound_model, order_wildcard_errors,
    share_root_view_data, without_head_prop,
};
use crate::models::User;
use crate::proprietary::authorization::share_session_with_policies;
use crate::routes::{self, RouteSettings};
use crate::services::mail::SmtpServiceProvider;
use crate::services::storage::quota::render_quota_exceeded;

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_migrations(laravel::db::migrations!("database/migrations"))
        .with_schema(laravel::db::schema!("database/schema"))
        .with_providers(|providers| {
            providers.add(SmtpServiceProvider);
        })
        .with_auth(|auth, _| {
            auth.session::<model::Users<User>>();
        })
        .with_routing(|routing, config| {
            let settings = RouteSettings::from_config(config);
            routing
                .web(move |route| routes::web::routes(route, settings))
                .api(move |route| routes::api::routes(route, settings))
                .routes(routes::api::instance_mcp)
                .channels(routes::channels::routes)
                .routes(routes::web::health);
        })
        .with_middleware(configure_middleware)
        .with_errors(|errors, _| {
            errors
                .dont_flash(["config.bind_password", "config.sp_private_key"])
                .render(render_quota_exceeded)
                .render(errors::render_run_quota_exceeded)
                .render(errors::render_unresolved_variable)
                .respond(errors::render_error_page);
        })
}

pub fn create() -> Application {
    let application = configure().create();
    errors::remember_routes(application.routes());
    application
}

/// Run the console command given on the command line, or serve the application.
pub fn run() -> ExitCode {
    match configure().try_create() {
        Ok(application) => {
            errors::remember_routes(application.routes());
            application.run()
        }
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

/// The reverse proxies whose `X-Forwarded-*` headers are believed.
#[derive(Debug, Clone, Section)]
struct Proxies {
    #[env(
        "TRUSTED_PROXIES",
        default = "127.0.0.1,::1,10.0.0.0/8,172.16.0.0/12,192.168.0.0/16,169.254.0.0/16,fc00::/7,fe80::/10"
    )]
    trusted: String,
}

fn configure_middleware(middleware: &mut MiddlewareConfig, config: &Config) {
    let trusted: Vec<&str> = config
        .section::<Proxies>()
        .trusted
        .split(',')
        .map(str::trim)
        .filter(|proxy| !proxy.is_empty())
        .collect();
    if !trusted.is_empty()
        && let Err(error) = middleware.try_trust_proxies(trusted)
    {
        tracing::warn!("trusting no proxies: {error}");
    }

    let max_request_bytes = errors::max_request_bytes(&config.section::<Puppetflow>().media);

    middleware
        .replace(TrimStrings::except(["code", "default_flow_code"]))
        .replace(PreventRequestForgery::new().except(["sso/saml/acs", "oauth/register", "oauth/register/*"]))
        .append(add_security_headers)
        .append(LimitBody::bytes(max_request_bytes))
        .append(LimitUploads::bytes(max_request_bytes))
        .append(Timeout::after(300.seconds()))
        .append(layer(
            CompressionLayer::new()
                .no_br()
                .no_deflate()
                .no_zstd()
                .compress_when(SizeAbove::new(256).and(compressible_content_type)),
        ))
        .append(order_wildcard_errors)
        .append(errors::answer_other_methods)
        .web(|web| {
            web.append(share_session_with_policies)
                .append(ensure_valid_license)
                .append(authenticate_safe_mode_user)
                .append(ensure_active_sso_session)
                .append(share_root_view_data)
                .append(keep_fragment_redirects)
                .append(name_missing_bound_model)
                .append(inertia::middleware(HandleInertiaRequests))
                .append(without_head_prop);
        })
        .api(|api| {
            api.append(ensure_valid_license);
        });
}

const COMPRESSIBLE_CONTENT_TYPES: [&str; 11] = [
    "text/html",
    "application/javascript",
    "application/json",
    "application/xml",
    "application/rss+xml",
    "text/css",
    "text/javascript",
    "text/plain",
    "text/xml",
    "image/svg+xml",
    "application/x-javascript",
];

fn compressible_content_type(
    _status: StatusCode,
    _version: Version,
    headers: &HeaderMap,
    _extensions: &Extensions,
) -> bool {
    headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .is_some_and(|mime| COMPRESSIBLE_CONTENT_TYPES.contains(&mime.trim().to_ascii_lowercase().as_str()))
}
