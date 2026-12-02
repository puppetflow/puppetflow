//! An OAuth 2 authorization server that reads and writes the `oauth_*` tables, access tokens,
//! authorization codes and refresh tokens in the same formats as Laravel Passport.

pub mod crypto;
pub mod server;
pub mod token;

pub use server::{
    AuthorizationQuery, AuthorizationRequest, Client, OAuthError, SCOPES, TokenRequest, build_query,
    complete_authorization_request, create_authorization_code_client, find_client, has_granted_scopes,
    is_access_token_revoked, issue_token, revoke_access_token, revoke_client, validate_authorization_request,
};
pub use token::{AccessTokenClaims, PassportKeys};
