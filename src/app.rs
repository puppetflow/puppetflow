use laravel::config::{Config, Section};
use laravel::foundation::ApplicationBuilder;
use laravel::http::MiddlewareConfig;
use laravel::http::middleware::{LimitBody, LimitUploads, PreventRequestForgery, TrimStrings};
use laravel::{Application, inertia, model};

use crate::config::puppetflow::Puppetflow;
use crate::http::errors;
use crate::http::middleware::{
    HandleInertiaRequests, add_security_headers, authenticate_safe_mode_user, ensure_active_sso_session,
    ensure_valid_license, share_root_view_data,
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
                .health("/up");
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
    configure().create()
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
        .web(|web| {
            web.append(share_session_with_policies)
                .append(ensure_valid_license)
                .append(authenticate_safe_mode_user)
                .append(ensure_active_sso_session)
                .append(share_root_view_data)
                .append(inertia::middleware(HandleInertiaRequests));
        })
        .api(|api| {
            api.append(ensure_valid_license);
        });
}
