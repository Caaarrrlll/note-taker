//! Remote spaces (ROADMAP D8): talk to a self-hosted note-server over HTTPS.
//!
//! The desktop signs in once (`/api/auth/device`) and keeps the returned device
//! token in the OS keychain. Every note command for a remote space is then sent
//! as `POST <server>/api/<command>` with the same JSON arguments the desktop
//! commands take, plus `Authorization: Bearer <token>`. The server runs the
//! same services, so responses have exactly the shape the frontend expects.

use std::time::Duration;

use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::{json, Value};

use note_core::error::{AppError, AppResult};

const CSRF_HEADER: &str = "X-Requested-With";
const CSRF_VALUE: &str = "note-taker";

/// `https://host[:port]` without a trailing slash. Plain `http://` is only
/// accepted for localhost (development and tests): tokens must not travel unencrypted.
pub fn normalize_url(url: &str) -> AppResult<String> {
    let url = url.trim().trim_end_matches('/');
    let parsed = url::Url::parse(url).map_err(|_| AppError::Invalid("Enter the server address, e.g. https://notes.example.org".into()))?;
    let local = matches!(parsed.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
    match parsed.scheme() {
        "https" => {}
        "http" if local => {}
        "http" => return Err(AppError::Invalid("Use https:// — sign-in tokens must not be sent unencrypted".into())),
        _ => return Err(AppError::Invalid("Enter the server address, e.g. https://notes.example.org".into())),
    }
    if parsed.host_str().is_none() || parsed.path() != "/" && !parsed.path().is_empty() {
        return Err(AppError::Invalid("Enter only the server address, without a path".into()));
    }
    Ok(url.to_string())
}

fn http() -> AppResult<reqwest::Client> {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(60))
        .build()
        .map_err(|e| AppError::Internal(format!("HTTP client: {e}")))
}

fn unreachable(base: &str, e: reqwest::Error) -> AppError {
    AppError::Invalid(format!("Can't reach {base}: {e}"))
}

#[derive(Deserialize)]
struct ErrorBody {
    kind: String,
    message: String,
}

/// Turn a non-2xx answer into the same error the local services would give.
async fn server_error(response: reqwest::Response) -> AppError {
    let status = response.status();
    match response.json::<ErrorBody>().await {
        Ok(body) if body.kind == "unauthenticated" => AppError::Unauthenticated,
        Ok(body) if body.kind == "invalidCredentials" => AppError::InvalidCredentials,
        Ok(body) => AppError::Invalid(body.message),
        Err(_) => AppError::Invalid(format!("The server answered {status}. Is this a Note Taker server?")),
    }
}

/// "Test connection": does a Note Taker server answer at `url`?
pub async fn check_server(url: &str) -> AppResult<()> {
    let base = normalize_url(url)?;
    let response = http()?
        .get(format!("{base}/api/auth/status"))
        .send()
        .await
        .map_err(|e| unreachable(&base, e))?;
    if !response.status().is_success() {
        return Err(AppError::Invalid(format!(
            "{base} answered {}. Is this a Note Taker server?",
            response.status()
        )));
    }
    response
        .json::<Value>()
        .await
        .ok()
        .filter(|v| v.get("needsSetup").is_some())
        .map(|_| ())
        .ok_or_else(|| AppError::Invalid(format!("{base} doesn't look like a Note Taker server")))
}

/// Sign this device in; returns the device token to keep in the keychain.
pub async fn sign_in(url: &str, email: &str, password: &str, device_name: &str) -> AppResult<String> {
    let base = normalize_url(url)?;
    let response = http()?
        .post(format!("{base}/api/auth/device"))
        .header(CSRF_HEADER, CSRF_VALUE)
        .json(&json!({ "email": email, "password": password, "deviceName": device_name }))
        .send()
        .await
        .map_err(|e| unreachable(&base, e))?;
    if !response.status().is_success() {
        return Err(server_error(response).await);
    }
    #[derive(Deserialize)]
    struct SignedIn {
        token: String,
    }
    let signed_in: SignedIn = response
        .json()
        .await
        .map_err(|e| AppError::Invalid(format!("Unexpected answer from {base}: {e}")))?;
    Ok(signed_in.token)
}

/// Best effort: revoke this device's token on the server.
pub async fn sign_out(url: &str, token: &str) {
    if let (Ok(base), Ok(client)) = (normalize_url(url), http()) {
        let _ = client
            .post(format!("{base}/api/auth/device/sign-out"))
            .header(CSRF_HEADER, CSRF_VALUE)
            .bearer_auth(token)
            .send()
            .await;
    }
}

/// A signed-in connection to one server.
#[derive(Clone)]
pub struct RemoteClient {
    base: String,
    token: String,
    http: reqwest::Client,
}

impl RemoteClient {
    pub fn new(url: &str, token: String) -> AppResult<Self> {
        Ok(Self { base: normalize_url(url)?, token, http: http()? })
    }

    /// Run a note command on the server and decode its answer.
    pub async fn call<T: DeserializeOwned>(&self, command: &str, args: Value) -> AppResult<T> {
        let response = self
            .http
            .post(format!("{}/api/{command}", self.base))
            .header(CSRF_HEADER, CSRF_VALUE)
            .bearer_auth(&self.token)
            .json(&args)
            .send()
            .await
            .map_err(|e| unreachable(&self.base, e))?;
        if !response.status().is_success() {
            return Err(server_error(response).await);
        }
        response
            .json::<T>()
            .await
            .map_err(|e| AppError::Invalid(format!("Unexpected answer from {}: {e}", self.base)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_must_be_https_except_on_localhost() {
        assert_eq!(normalize_url(" https://notes.example.org/ ").unwrap(), "https://notes.example.org");
        assert_eq!(normalize_url("http://127.0.0.1:8080").unwrap(), "http://127.0.0.1:8080");
        assert!(normalize_url("http://notes.example.org").is_err(), "no plain HTTP over the network");
        assert!(normalize_url("notes.example.org").is_err());
        assert!(normalize_url("https://notes.example.org/api").is_err(), "no path");
        assert!(normalize_url("ftp://notes.example.org").is_err());
    }
}
