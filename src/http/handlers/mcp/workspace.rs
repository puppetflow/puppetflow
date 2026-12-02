use laravel::db::{self, col, values};
use laravel::http::StatusCode;
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::time::Timestamp;
use laravel::validation::{InvalidInput, Rule, Rules, ValidatesRequest};
use serde_json::{Value, json};

use crate::http::CurrentContext;
use crate::models::{Flow, McpAccessToken, McpOauthClient, McpOauthConnection, User, Workspace, WorkspaceMcpSetting};
use crate::proprietary::policies::{FlowPolicy, WorkspacePolicy};
use crate::proprietary::services::feature_flags;
use crate::rules::{DistinctItem, PhpBoolean, php_bool};
use crate::services::mcp::{broker, oauth_client, tool_service};
use crate::support::json_column::{self, JsonText};

/// The schemes Laravel's `url` rule accepts without parameters.
const LARAVEL_URL_SCHEMES: &[&str] = &[
    "aaa",
    "aaas",
    "about",
    "acap",
    "acct",
    "acd",
    "acr",
    "adiumxtra",
    "adt",
    "afp",
    "afs",
    "aim",
    "amss",
    "android",
    "appdata",
    "apt",
    "ark",
    "attachment",
    "aw",
    "barion",
    "beshare",
    "bitcoin",
    "bitcoincash",
    "blob",
    "bolo",
    "browserext",
    "calculator",
    "callto",
    "cap",
    "cast",
    "casts",
    "chrome",
    "chrome-extension",
    "cid",
    "coap",
    "coap+tcp",
    "coap+ws",
    "coaps",
    "coaps+tcp",
    "coaps+ws",
    "com-eventbrite-attendee",
    "content",
    "conti",
    "crid",
    "cvs",
    "dab",
    "data",
    "dav",
    "diaspora",
    "dict",
    "did",
    "dis",
    "dlna-playcontainer",
    "dlna-playsingle",
    "dns",
    "dntp",
    "dpp",
    "drm",
    "drop",
    "dtn",
    "dvb",
    "ed2k",
    "elsi",
    "example",
    "facetime",
    "fax",
    "feed",
    "feedready",
    "file",
    "filesystem",
    "finger",
    "first-run-pen-experience",
    "fish",
    "fm",
    "ftp",
    "fuchsia-pkg",
    "geo",
    "gg",
    "git",
    "gizmoproject",
    "go",
    "gopher",
    "graph",
    "gtalk",
    "h323",
    "ham",
    "hcap",
    "hcp",
    "http",
    "https",
    "hxxp",
    "hxxps",
    "hydrazone",
    "iax",
    "icap",
    "icon",
    "im",
    "imap",
    "info",
    "iotdisco",
    "ipn",
    "ipp",
    "ipps",
    "irc",
    "irc6",
    "ircs",
    "iris",
    "iris.beep",
    "iris.lwz",
    "iris.xpc",
    "iris.xpcs",
    "isostore",
    "itms",
    "jabber",
    "jar",
    "jms",
    "keyparc",
    "lastfm",
    "ldap",
    "ldaps",
    "leaptofrogans",
    "lorawan",
    "lvlt",
    "magnet",
    "mailserver",
    "mailto",
    "maps",
    "market",
    "message",
    "mid",
    "mms",
    "modem",
    "mongodb",
    "moz",
    "ms-access",
    "ms-browser-extension",
    "ms-calculator",
    "ms-drive-to",
    "ms-enrollment",
    "ms-excel",
    "ms-eyecontrolspeech",
    "ms-gamebarservices",
    "ms-gamingoverlay",
    "ms-getoffice",
    "ms-help",
    "ms-infopath",
    "ms-inputapp",
    "ms-lockscreencomponent-config",
    "ms-media-stream-id",
    "ms-mixedrealitycapture",
    "ms-mobileplans",
    "ms-officeapp",
    "ms-people",
    "ms-project",
    "ms-powerpoint",
    "ms-publisher",
    "ms-restoretabcompanion",
    "ms-screenclip",
    "ms-screensketch",
    "ms-search",
    "ms-search-repair",
    "ms-secondary-screen-controller",
    "ms-secondary-screen-setup",
    "ms-settings",
    "ms-settings-airplanemode",
    "ms-settings-bluetooth",
    "ms-settings-camera",
    "ms-settings-cellular",
    "ms-settings-cloudstorage",
    "ms-settings-connectabledevices",
    "ms-settings-displays-topology",
    "ms-settings-emailandaccounts",
    "ms-settings-language",
    "ms-settings-location",
    "ms-settings-lock",
    "ms-settings-nfctransactions",
    "ms-settings-notifications",
    "ms-settings-power",
    "ms-settings-privacy",
    "ms-settings-proximity",
    "ms-settings-screenrotation",
    "ms-settings-wifi",
    "ms-settings-workplace",
    "ms-spd",
    "ms-sttoverlay",
    "ms-transit-to",
    "ms-useractivityset",
    "ms-virtualtouchpad",
    "ms-visio",
    "ms-walk-to",
    "ms-whiteboard",
    "ms-whiteboard-cmd",
    "ms-word",
    "msnim",
    "msrp",
    "msrps",
    "mss",
    "mtqp",
    "mumble",
    "mupdate",
    "mvn",
    "news",
    "nfs",
    "ni",
    "nih",
    "nntp",
    "notes",
    "ocf",
    "oid",
    "onenote",
    "onenote-cmd",
    "opaquelocktoken",
    "openpgp4fpr",
    "pack",
    "palm",
    "paparazzi",
    "payto",
    "pkcs11",
    "platform",
    "pop",
    "pres",
    "prospero",
    "proxy",
    "pwid",
    "psyc",
    "pttp",
    "qb",
    "query",
    "redis",
    "rediss",
    "reload",
    "res",
    "resource",
    "rmi",
    "rsync",
    "rtmfp",
    "rtmp",
    "rtsp",
    "rtsps",
    "rtspu",
    "s3",
    "secondlife",
    "service",
    "session",
    "sftp",
    "sgn",
    "shttp",
    "sieve",
    "simpleledger",
    "sip",
    "sips",
    "skype",
    "smb",
    "sms",
    "smtp",
    "snews",
    "snmp",
    "soap.beep",
    "soap.beeps",
    "soldat",
    "spiffe",
    "spotify",
    "ssh",
    "steam",
    "stun",
    "stuns",
    "submit",
    "svn",
    "tag",
    "teamspeak",
    "tel",
    "teliaeid",
    "telnet",
    "tftp",
    "tg",
    "things",
    "thismessage",
    "tip",
    "tn3270",
    "tool",
    "ts3server",
    "turn",
    "turns",
    "tv",
    "udp",
    "unreal",
    "urn",
    "ut2004",
    "v-event",
    "vemmi",
    "ventrilo",
    "videotex",
    "vnc",
    "view-source",
    "wais",
    "webcal",
    "wpid",
    "ws",
    "wss",
    "wtai",
    "wyciwyg",
    "xcon",
    "xcon-userid",
    "xfire",
    "xmlrpc.beep",
    "xmlrpc.beeps",
    "xmpp",
    "xri",
    "ymsgr",
    "z39.50",
    "z39.50r",
    "z39.50s",
];

#[laravel::input]
#[validate(authenticated)]
pub struct UpdateSetting {
    #[validate(required, PhpBoolean)]
    enabled: Value,
    #[validate(required, PhpBoolean)]
    include_unexposed_flow_previews: Value,
    enabled_tools: Option<Vec<String>>,
}

#[laravel::input]
#[validate(authenticated)]
pub struct StoreToken {
    #[validate(required, max_length(255))]
    name: String,
}

#[laravel::input]
pub struct StoreOauthClient {
    #[validate(required, max_length(255))]
    name: String,
    #[validate(required, max_length(2048))]
    redirect_uri: String,
}

impl ValidatesRequest for StoreOauthClient {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        request.authenticated().await
    }

    async fn rules(&self, _request: &Request, rules: Rules) -> laravel::Result<Rules> {
        Ok(rules.field("redirect_uri", [Rule::url(LARAVEL_URL_SCHEMES.iter().copied())]))
    }
}

#[laravel::input]
#[validate(authenticated)]
pub struct UpdateFlow {
    #[validate(required)]
    available_in_mcp: bool,
}

#[laravel::input]
#[validate(authenticated)]
pub struct BulkUpdateFlows {
    #[validate(required)]
    available_in_mcp: bool,
    #[validate(each(DistinctItem))]
    flow_ids: Option<Vec<String>>,
}

pub async fn update(
    CurrentContext { user, workspace, .. }: CurrentContext,
    Valid(input): Valid<UpdateSetting>,
) -> laravel::Result<Response> {
    feature_flags::abort_if_disabled("mcp_enabled").await?;
    abort_if_setting_stale(&workspace).await?;
    user.authorize(WorkspacePolicy::update, &workspace).await?;

    let accepted = tool_service::accepted_tool_names().await?;
    if let Some(tools) = &input.enabled_tools {
        let mut errors = InvalidInput::new();
        let mut invalid = false;
        for (index, tool) in tools.iter().enumerate() {
            if !accepted.contains(tool) {
                errors = errors.with(
                    format!("enabled_tools.{index}"),
                    format!("The selected enabled_tools.{index} is invalid."),
                );
                invalid = true;
            }
        }
        if invalid {
            return Err(errors.into());
        }
    }
    let enabled_tools: Vec<Value> = match input.enabled_tools {
        Some(tools) => tools.into_iter().map(Value::String).collect(),
        None => tool_service::all_tool_names()
            .await?
            .into_iter()
            .map(Value::String)
            .collect(),
    };
    let enabled_tools = tool_service::normalize_tool_names(&enabled_tools).await?;

    let enabled = php_bool(&input.enabled);
    let include_unexposed_flow_previews = php_bool(&input.include_unexposed_flow_previews);
    let existing = WorkspaceMcpSetting::query()
        .filter(WorkspaceMcpSetting::workspace_id.eq(&workspace.id))
        .first()
        .await?;
    let setting = match existing {
        Some(mut setting) => {
            json_column::update(&mut setting, |setting| {
                setting.enabled = enabled;
                setting.include_unexposed_flow_previews = include_unexposed_flow_previews;
                setting.enabled_tools = JsonText(Some(json!(enabled_tools)));
            })
            .await?;
            setting
        }
        None => {
            create!(WorkspaceMcpSetting {
                workspace_id: &workspace.id,
                enabled,
                include_unexposed_flow_previews,
                enabled_tools: Some(json!(enabled_tools)),
            })
            .await?
        }
    };

    Ok(Json(json!({
        "enabled": setting.enabled,
        "include_unexposed_flow_previews": setting.include_unexposed_flow_previews,
        "enabled_tools": tool_service::configured_tool_names(&setting).await?,
    }))
    .into_response())
}

pub async fn store_token(
    CurrentContext { user, workspace, .. }: CurrentContext,
    Valid(input): Valid<StoreToken>,
) -> laravel::Result<Response> {
    feature_flags::abort_if_disabled("mcp_enabled").await?;
    abort_if_setting_stale(&workspace).await?;
    user.authorize(WorkspacePolicy::update, &workspace).await?;

    let plain_token = format!("mcp_{}", laravel::str::random(56));
    let token = create!(McpAccessToken {
        workspace_id: &workspace.id,
        user_id: &user.id,
        name: &input.name,
        token_hash: broker::sha256(&plain_token),
        token_preview: broker::token_preview(&plain_token),
    })
    .await?;

    Ok((
        StatusCode::CREATED,
        Json(json!({
            "token": serialize_token(&token).await?,
            "plain_token": plain_token,
        })),
    )
        .into_response())
}

pub async fn revoke_token(
    CurrentContext { user, workspace, .. }: CurrentContext,
    mut mcp_access_token: McpAccessToken,
) -> laravel::Result<Response> {
    user.authorize(WorkspacePolicy::update, &workspace).await?;
    laravel::abort_unless(mcp_access_token.workspace_id == workspace.id, 404)?;

    update!(mcp_access_token {
        revoked_at: Some(laravel::now().timestamp()),
    })
    .await?;

    Ok(Json(serialize_token(&mcp_access_token).await?).into_response())
}

pub async fn store_oauth_client(
    CurrentContext { user, workspace, .. }: CurrentContext,
    request: Request,
) -> laravel::Result<Response> {
    feature_flags::abort_if_disabled("mcp_enabled").await?;
    user.authorize(WorkspacePolicy::update, &workspace).await?;
    let input: StoreOauthClient = request.validate().await?;

    let (_, registration) = oauth_client::create(
        Some(&workspace),
        &input.name,
        std::slice::from_ref(&input.redirect_uri),
        Some(&user),
        false,
    )
    .await?;

    Ok((StatusCode::CREATED, Json(serialize_oauth_client(&registration).await?)).into_response())
}

pub async fn revoke_oauth_client(
    CurrentContext { user, workspace, .. }: CurrentContext,
    mut mcp_oauth_client: McpOauthClient,
) -> laravel::Result<Response> {
    user.authorize(WorkspacePolicy::update, &workspace).await?;
    laravel::abort_unless(
        mcp_oauth_client.workspace_id.as_deref() == Some(workspace.id.as_str()),
        404,
    )?;

    let oauth_client_id = mcp_oauth_client.oauth_client_id;
    db::table("oauth_clients")
        .filter(col("id").eq(oauth_client_id))
        .update(values! { revoked: true })
        .await?;
    let token_ids: Vec<String> = db::table("oauth_access_tokens")
        .filter(col("client_id").eq(oauth_client_id))
        .pluck("id")
        .await?;
    if !token_ids.is_empty() {
        db::table("oauth_access_tokens")
            .filter(col("id").is_in(token_ids.clone()))
            .update(values! { revoked: true })
            .await?;
        db::table("oauth_refresh_tokens")
            .filter(col("access_token_id").is_in(token_ids))
            .update(values! { revoked: true })
            .await?;
    }
    update!(McpOauthConnection::query()
        .filter(McpOauthConnection::workspace_id.eq(&workspace.id))
        .filter(McpOauthConnection::oauth_client_id.eq(oauth_client_id)) {
        revoked_at: Some(laravel::now().timestamp()),
    })
    .await?;

    update!(mcp_oauth_client {
        revoked_at: Some(laravel::now().timestamp()),
    })
    .await?;

    Ok(Json(serialize_oauth_client(&mcp_oauth_client).await?).into_response())
}

pub async fn revoke_oauth_connection(
    CurrentContext { user, workspace, .. }: CurrentContext,
    mut mcp_oauth_connection: McpOauthConnection,
) -> laravel::Result<Response> {
    user.authorize(WorkspacePolicy::update, &workspace).await?;
    laravel::abort_unless(mcp_oauth_connection.workspace_id == workspace.id, 404)?;

    let token_id = mcp_oauth_connection.oauth_access_token_id.clone();
    db::table("oauth_access_tokens")
        .filter(col("id").eq(&token_id))
        .update(values! { revoked: true })
        .await?;
    db::table("oauth_refresh_tokens")
        .filter(col("access_token_id").eq(&token_id))
        .update(values! { revoked: true })
        .await?;
    update!(mcp_oauth_connection {
        revoked_at: Some(laravel::now().timestamp()),
    })
    .await?;

    let connection = &mcp_oauth_connection;
    Ok(Json(json!({
        "id": connection.id,
        "oauth_client_id": connection.oauth_client_id,
        "client_name": connection.client_name,
        "last_used_at": connection.last_used_at.as_ref().map(iso8601),
        "revoked_at": connection.revoked_at.as_ref().map(iso8601),
        "created_at": connection.created_at.as_ref().map(iso8601),
        "user": user_summary(Some(&connection.user_id)).await?,
    }))
    .into_response())
}

pub async fn update_flow(
    CurrentContext { user, workspace, .. }: CurrentContext,
    mut flow: Flow,
    Valid(input): Valid<UpdateFlow>,
) -> laravel::Result<Response> {
    feature_flags::abort_if_disabled("mcp_enabled").await?;
    laravel::abort_unless(flow.workspace_id == workspace.id, 404)?;
    abort_if_setting_stale(&workspace).await?;
    user.authorize(FlowPolicy::update, &flow).await?;

    update!(flow {
        available_in_mcp: input.available_in_mcp,
    })
    .await?;

    Ok(Json(json!({
        "id": flow.id,
        "available_in_mcp": flow.available_in_mcp,
    }))
    .into_response())
}

pub async fn bulk_update_flows(
    CurrentContext { user, workspace, .. }: CurrentContext,
    Valid(input): Valid<BulkUpdateFlows>,
) -> laravel::Result<Response> {
    feature_flags::abort_if_disabled("mcp_enabled").await?;
    abort_if_setting_stale(&workspace).await?;
    user.authorize(WorkspacePolicy::update, &workspace).await?;

    let mut query = Flow::query().filter(Flow::workspace_id.eq(&workspace.id));
    if let Some(flow_ids) = input.flow_ids.filter(|flow_ids| !flow_ids.is_empty()) {
        query = query.filter(Flow::id.is_in(flow_ids));
    }
    let count = update!(query {
        available_in_mcp: input.available_in_mcp,
    })
    .await?;

    Ok(Json(json!({ "updated": count })).into_response())
}

async fn abort_if_setting_stale(workspace: &Workspace) -> laravel::Result<()> {
    let setting = WorkspaceMcpSetting::first_where(WorkspaceMcpSetting::workspace_id.eq(&workspace.id)).await?;
    match setting {
        Some(setting) => feature_flags::abort_if_stale(setting.stale),
        None => Ok(()),
    }
}

async fn serialize_token(token: &McpAccessToken) -> laravel::Result<Value> {
    Ok(json!({
        "id": token.id,
        "name": token.name,
        "token_preview": token.token_preview,
        "last_used_at": token.last_used_at.as_ref().map(iso8601),
        "revoked_at": token.revoked_at.as_ref().map(iso8601),
        "created_at": token.created_at.as_ref().map(iso8601),
        "user": user_summary(Some(&token.user_id)).await?,
    }))
}

async fn serialize_oauth_client(client: &McpOauthClient) -> laravel::Result<Value> {
    Ok(json!({
        "id": client.id,
        "oauth_client_id": client.oauth_client_id,
        "name": client.name,
        "redirect_uri": client.redirect_uri,
        "revoked_at": client.revoked_at.as_ref().map(iso8601),
        "created_at": client.created_at.as_ref().map(iso8601),
        "user": user_summary(client.user_id.as_deref()).await?,
    }))
}

async fn user_summary(user_id: Option<&str>) -> laravel::Result<Value> {
    let Some(user_id) = user_id else {
        return Ok(Value::Null);
    };

    Ok(User::find(user_id)
        .await?
        .map_or(Value::Null, |user| json!({ "id": user.id, "name": user.name })))
}

fn iso8601(value: &Timestamp) -> String {
    value.strftime("%Y-%m-%dT%H:%M:%S+00:00").to_string()
}
