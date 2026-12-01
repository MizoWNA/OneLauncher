//! Ely.by accounts through its Yggdrasil-compatible authserver
//!
//! The password is only sent once, to log in; after that the access token is
//! validated and refreshed with the client token, like the vanilla launcher did
//! before Microsoft accounts. Two-factor accounts are logged in by appending the
//! code to the password, as Ely.by's docs describe.

use chrono::{TimeDelta, Utc};
use reqwest::{Client, StatusCode};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::data::{AccountKind, MinecraftAccount};
use crate::error::{AuthError, AuthResult};

pub const AUTHSERVER_URL: &str = "https://authserver.ely.by";

/// What authlib-injector is pointed at in game, its built-in shorthand for Ely.by
pub const AUTHLIB_INJECTOR_TARGET: &str = "ely.by";

const TWO_FACTOR_MESSAGE: &str = "two factor";

/// How long a token is trusted before a launch checks it with the authserver again
pub(crate) const TRUST_FOR: TimeDelta = TimeDelta::hours(1);

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AuthenticateRequest<'a> {
    username: &'a str,
    password: &'a str,
    client_token: String,
    request_user: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RefreshRequest<'a> {
    access_token: &'a str,
    client_token: &'a str,
    request_user: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ValidateRequest<'a> {
    access_token: &'a str,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SessionResponse {
    access_token: String,
    client_token: String,
    selected_profile: Option<Profile>,
}

#[derive(Deserialize)]
struct Profile {
    id: String,
    name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ErrorResponse {
    #[serde(default)]
    error_message: String,
}

/// Logs in with a nickname or email and password, `two_factor` is the
/// authenticator code when the account asks for one
#[tracing::instrument(level = "debug", skip_all)]
pub async fn authenticate(
    client: &Client,
    login: &str,
    password: &str,
    two_factor: Option<&str>,
) -> AuthResult<MinecraftAccount> {
    authenticate_at(client, AUTHSERVER_URL, login, password, two_factor).await
}

async fn authenticate_at(
    client: &Client,
    server: &str,
    login: &str,
    password: &str,
    two_factor: Option<&str>,
) -> AuthResult<MinecraftAccount> {
    let password = match two_factor.map(str::trim).filter(|code| !code.is_empty()) {
        Some(code) => format!("{password}:{code}"),
        None => password.to_string(),
    };
    let request = AuthenticateRequest {
        username: login.trim(),
        password: &password,
        client_token: Uuid::new_v4().simple().to_string(),
        request_user: false,
    };

    let response = client
        .post(format!("{server}/auth/authenticate"))
        .json(&request)
        .send()
        .await
        .map_err(elyby_request_error)?;

    let status = response.status();
    if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
        let message = error_message(response).await;
        return Err(if message.to_lowercase().contains(TWO_FACTOR_MESSAGE) {
            AuthError::ElyByTwoFactorRequired
        } else {
            AuthError::ElyByInvalidCredentials
        });
    }

    account_from_session(read_session(response).await?)
}

/// Renews the access token with the client token saved in `refresh_token`
#[tracing::instrument(level = "debug", skip_all, fields(username = %account.username))]
pub async fn refresh(client: &Client, account: &MinecraftAccount) -> AuthResult<MinecraftAccount> {
    refresh_at(client, AUTHSERVER_URL, account).await
}

async fn refresh_at(
    client: &Client,
    server: &str,
    account: &MinecraftAccount,
) -> AuthResult<MinecraftAccount> {
    let request = RefreshRequest {
        access_token: &account.access_token,
        client_token: &account.refresh_token,
        request_user: false,
    };

    let response = client
        .post(format!("{server}/auth/refresh"))
        .json(&request)
        .send()
        .await
        .map_err(elyby_request_error)?;

    let status = response.status();
    if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
        return Err(AuthError::SessionExpired {
            username: account.username.clone(),
        });
    }

    let mut refreshed = account_from_session(read_session(response).await?)?;
    // A refresh without a profile keeps the one the account already had
    refreshed.id = account.id;
    if refreshed.username.is_empty() {
        refreshed.username.clone_from(&account.username);
    }
    Ok(refreshed)
}

/// Whether the authserver still accepts the access token
#[tracing::instrument(level = "debug", skip_all)]
pub async fn validate(client: &Client, access_token: &str) -> AuthResult<bool> {
    validate_at(client, AUTHSERVER_URL, access_token).await
}

async fn validate_at(client: &Client, server: &str, access_token: &str) -> AuthResult<bool> {
    let response = client
        .post(format!("{server}/auth/validate"))
        .json(&ValidateRequest { access_token })
        .send()
        .await
        .map_err(elyby_request_error)?;
    Ok(response.status().is_success())
}

/// Whether a launch can use the token without asking the authserver first
pub fn recently_checked(account: &MinecraftAccount) -> bool {
    account.expires > Utc::now()
}

async fn read_session(response: reqwest::Response) -> AuthResult<SessionResponse> {
    let status = response.status();
    let body = response.text().await.map_err(elyby_request_error)?;
    if !status.is_success() {
        return Err(AuthError::ElyBy(format!(
            "the Ely.by authserver answered {status}: {body}"
        )));
    }
    serde_json::from_str(&body)
        .map_err(|err| AuthError::ElyBy(format!("unexpected Ely.by response: {err}")))
}

async fn error_message(response: reqwest::Response) -> String {
    response
        .json::<ErrorResponse>()
        .await
        .map(|err| err.error_message)
        .unwrap_or_default()
}

fn account_from_session(session: SessionResponse) -> AuthResult<MinecraftAccount> {
    let profile = session
        .selected_profile
        .ok_or_else(|| AuthError::ElyBy("this Ely.by account has no Minecraft profile".into()))?;
    let id = Uuid::parse_str(&profile.id)
        .map_err(|err| AuthError::ElyBy(format!("Ely.by sent an invalid profile id: {err}")))?;

    Ok(MinecraftAccount {
        id,
        username: profile.name,
        access_token: session.access_token,
        // Yggdrasil refreshes with the client token, so it is kept where Microsoft keeps its refresh token
        refresh_token: session.client_token,
        expires: Utc::now() + TRUST_FOR,
        kind: AccountKind::ElyBy,
        signed_out: false,
    })
}

fn elyby_request_error(err: reqwest::Error) -> AuthError {
    let message = format!(
        "Couldn't reach Ely.by: {}",
        oneclient_net::error_chain(&err)
    );
    if err.is_connect() || err.is_timeout() {
        AuthError::ElyByUnreachable(message)
    } else {
        AuthError::ElyBy(message)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_becomes_an_elyby_account() {
        let session: SessionResponse = serde_json::from_str(
            r#"{"accessToken":"access","clientToken":"client",
                "selectedProfile":{"id":"ffc8fdc95824509e8a57c99b940fb996","name":"ErickSkrauch"}}"#,
        )
        .unwrap();

        let account = account_from_session(session).unwrap();
        assert_eq!(account.kind, AccountKind::ElyBy);
        assert_eq!(account.username, "ErickSkrauch");
        assert_eq!(
            account.id,
            Uuid::parse_str("ffc8fdc9-5824-509e-8a57-c99b940fb996").unwrap()
        );
        assert_eq!(account.access_token, "access");
        assert_eq!(account.refresh_token, "client");
        assert!(recently_checked(&account));
    }

    #[test]
    fn a_session_without_a_profile_is_refused() {
        let session: SessionResponse =
            serde_json::from_str(r#"{"accessToken":"a","clientToken":"c"}"#).unwrap();
        assert!(account_from_session(session).is_err());
    }

    /// Answers each request with whatever `reply` returns for its path and body,
    /// enough of an authserver to walk the login paths without the network
    async fn fake_authserver(
        reply: impl Fn(&str, &serde_json::Value) -> (u16, String) + Send + Sync + 'static,
    ) -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let reply = std::sync::Arc::new(reply);
        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    return;
                };
                let reply = reply.clone();
                tokio::spawn(async move {
                    let mut raw = Vec::new();
                    let mut buf = [0u8; 4096];
                    loop {
                        let n = socket.read(&mut buf).await.unwrap();
                        raw.extend_from_slice(&buf[..n]);
                        let text = String::from_utf8_lossy(&raw);
                        if let Some(end) = text.find("\r\n\r\n") {
                            let length = text[..end]
                                .lines()
                                .find_map(|l| {
                                    l.to_lowercase()
                                        .strip_prefix("content-length:")
                                        .map(|v| v.trim().parse::<usize>().unwrap())
                                })
                                .unwrap_or(0);
                            if raw.len() >= end + 4 + length || n == 0 {
                                break;
                            }
                        }
                    }
                    let text = String::from_utf8_lossy(&raw);
                    let (head, body) = text.split_once("\r\n\r\n").unwrap();
                    let path = head.split_whitespace().nth(1).unwrap().to_string();
                    let json = serde_json::from_str(body).unwrap_or(serde_json::Value::Null);
                    let (status, body) = reply(&path, &json);
                    let response = format!(
                        "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    socket.write_all(response.as_bytes()).await.unwrap();
                });
            }
        });
        format!("http://{addr}")
    }

    const SESSION: &str = r#"{"accessToken":"access","clientToken":"client",
        "selectedProfile":{"id":"ffc8fdc95824509e8a57c99b940fb996","name":"ErickSkrauch"}}"#;
    const TWO_FACTOR: &str = r#"{"error":"ForbiddenOperationException","errorMessage":"Account protected with two factor auth."}"#;
    const BAD_LOGIN: &str = r#"{"error":"ForbiddenOperationException","errorMessage":"Invalid credentials. Invalid email or password."}"#;

    #[tokio::test]
    async fn two_factor_accounts_are_asked_for_a_code_then_log_in() {
        let server = fake_authserver(|path, body| {
            assert_eq!(path, "/auth/authenticate");
            assert_eq!(body["username"], "erick@ely.by");
            match body["password"].as_str().unwrap() {
                "hunter2" => (401, TWO_FACTOR.into()),
                "hunter2:123456" => (200, SESSION.into()),
                _ => (401, BAD_LOGIN.into()),
            }
        })
        .await;
        let client = Client::new();

        let first = authenticate_at(&client, &server, " erick@ely.by ", "hunter2", None).await;
        assert!(
            matches!(first, Err(AuthError::ElyByTwoFactorRequired)),
            "{first:?}"
        );

        let wrong =
            authenticate_at(&client, &server, "erick@ely.by", "hunter2", Some("000000")).await;
        assert!(
            matches!(wrong, Err(AuthError::ElyByInvalidCredentials)),
            "{wrong:?}"
        );

        let account = authenticate_at(
            &client,
            &server,
            "erick@ely.by",
            "hunter2",
            Some(" 123456 "),
        )
        .await
        .unwrap();
        assert_eq!(account.username, "ErickSkrauch");
        assert_eq!(account.kind, AccountKind::ElyBy);
    }

    #[tokio::test]
    async fn refresh_sends_the_client_token_and_keeps_the_account() {
        let server = fake_authserver(|path, body| match path {
            "/auth/refresh" if body["clientToken"] == "client" && body["accessToken"] == "old" => (
                200,
                r#"{"accessToken":"new","clientToken":"client","selectedProfile":{"id":"ffc8fdc95824509e8a57c99b940fb996","name":"ErickSkrauch"}}"#.into(),
            ),
            "/auth/refresh" => (401, r#"{"errorMessage":"Token does not exist."}"#.into()),
            "/auth/validate" if body["accessToken"] == "live" => (200, String::new()),
            _ => (401, r#"{"errorMessage":"Token expired."}"#.into()),
        })
        .await;
        let client = Client::new();
        let mut account = account_from_session(serde_json::from_str(SESSION).unwrap()).unwrap();

        account.access_token = "old".into();
        let refreshed = refresh_at(&client, &server, &account).await.unwrap();
        assert_eq!(refreshed.access_token, "new");
        assert_eq!(refreshed.id, account.id);

        account.access_token = "gone".into();
        let expired = refresh_at(&client, &server, &account).await;
        assert!(
            matches!(expired, Err(AuthError::SessionExpired { .. })),
            "{expired:?}"
        );

        assert!(validate_at(&client, &server, "live").await.unwrap());
        assert!(!validate_at(&client, &server, "stale").await.unwrap());
    }

    #[tokio::test]
    async fn an_unreachable_authserver_is_transient() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let server = format!("http://{}", listener.local_addr().unwrap());
        drop(listener);

        let err = validate_at(&Client::new(), &server, "token")
            .await
            .unwrap_err();
        assert!(crate::store::is_transient_auth_error(&err), "{err:?}");
    }
}
