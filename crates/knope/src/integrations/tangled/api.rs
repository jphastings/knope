use miette::Diagnostic;
use reqwest::{Response, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

use super::identifier::InvalidIdentifier;
use crate::{
    app_config,
    integrations::http::{ApiRequestError, Client},
};

const SERVICE: &str = "Tangled";
const APPVIEW: &str = "https://api.tangled.org";
const ARTIFACT_COLLECTION: &str = "org.tangled.repo.artifact";

#[derive(Debug, Diagnostic, Error)]
pub(crate) enum Error {
    #[error("Could not find {what} on Tangled")]
    #[diagnostic(
        code(tangled::not_found),
        help("Check the `[tangled]` owner and repo in your knope config.")
    )]
    NotFound { what: String },
    #[error("Could not log in to Tangled as {identifier}: {message}")]
    #[diagnostic(
        code(tangled::login),
        help(
            "Check TANGLED_IDENTIFIER and TANGLED_APP_PASSWORD, and use an app password, not your account password."
        )
    )]
    Login { identifier: String, message: String },
    #[error(transparent)]
    #[diagnostic(transparent)]
    ApiRequest(#[from] ApiRequestError),
    #[error("Unexpected response from Tangled while {activity}: {message}")]
    #[diagnostic(code(tangled::api_response))]
    ApiResponse {
        activity: &'static str,
        message: String,
    },
    #[error("Tangled refused the upload as too large: {message}")]
    TooLarge { message: String },
    #[error(transparent)]
    #[diagnostic(transparent)]
    AppConfig(#[from] app_config::Error),
    #[error(transparent)]
    #[diagnostic(transparent)]
    InvalidIdentifier(#[from] InvalidIdentifier),
}

/// A failed request, keeping what XRPC says went wrong (the status and `error` code) so callers
/// can treat specific failures as answers rather than errors.
struct Failure {
    status: Option<StatusCode>,
    code: Option<String>,
    error: ApiRequestError,
}

impl From<Failure> for Error {
    fn from(failure: Failure) -> Self {
        Self::ApiRequest(failure.error)
    }
}

/// Like `handle_response`, but keeps the XRPC `error` code, which `handle_response` loses by
/// consuming the body into a string. Error text matches its format.
async fn check(
    response: Result<Response, reqwest_middleware::Error>,
    activity: &'static str,
) -> Result<Response, Failure> {
    let failure = |status, code, err: String| Failure {
        status,
        code,
        error: ApiRequestError {
            service: SERVICE.to_string(),
            err,
            activity: activity.to_string(),
        },
    };
    let response = response.map_err(|source| failure(None, None, source.to_string()))?;
    let Err(status_err) = response.error_for_status_ref() else {
        return Ok(response);
    };
    let status = response.status();
    let body = response.text().await.unwrap_or_default();
    let code = serde_json::from_str::<Value>(&body)
        .ok()
        .and_then(|json| json.get("error")?.as_str().map(str::to_string));
    Err(failure(
        Some(status),
        code,
        format!("{status_err} with body: {body}"),
    ))
}

async fn read_json<T: for<'de> Deserialize<'de>>(
    response: Response,
    activity: &'static str,
) -> Result<T, Error> {
    response.json().await.map_err(|err| Error::ApiResponse {
        activity,
        message: err.to_string(),
    })
}

#[derive(Deserialize)]
struct ResolveBody {
    actor: ActorBody,
    repo: Option<RepoBody>,
}

#[derive(Deserialize)]
struct ActorBody {
    did: String,
    handle: String,
    pds: Option<String>,
}

#[derive(Deserialize)]
struct RepoBody {
    uri: String,
    knot: Option<String>,
}

#[derive(Deserialize)]
struct SessionBody {
    did: String,
    #[serde(rename = "accessJwt")]
    access_jwt: String,
}

#[derive(Deserialize)]
struct TokenBody {
    token: String,
}

#[derive(Deserialize)]
struct BlobBody {
    blob: Value,
}

/// A record written to a knot; deleting it needs both.
#[derive(Debug, Deserialize)]
pub(crate) struct CreatedRecord {
    pub(crate) uri: String,
    pub(crate) cid: String,
}

#[derive(Clone, Debug)]
pub(crate) struct Session {
    pub(crate) did: String,
    pds: String,
    access_jwt: String,
}

#[derive(Debug)]
pub(crate) struct Actor {
    pub(crate) did: String,
    pub(crate) handle: String,
    pub(crate) pds: Option<String>,
    pub(crate) repo: Option<RepoRef>,
}

#[derive(Debug)]
pub(crate) struct RepoRef {
    pub(crate) did: String,
    pub(crate) knot: Option<String>,
}

pub(crate) async fn resolve_actor(
    client: &Client,
    identifier: &str,
    repo: Option<&str>,
) -> Result<Actor, Error> {
    const ACTIVITY: &str = "resolving an account";
    let mut query = vec![("identifier", identifier)];
    query.extend(repo.map(|name| ("name", name)));
    let response = client
        .get(format!(
            "{APPVIEW}/xrpc/org.tangled.temp.identity.resolveActor"
        ))
        .query(&query)
        .send()
        .await;
    let response = check(response, ACTIVITY).await.map_err(|failure| {
        if failure.code.as_deref() == Some("RecordNotFound") {
            Error::NotFound {
                what: repo.map_or_else(
                    || identifier.to_string(),
                    |name| format!("{identifier}/{name}"),
                ),
            }
        } else {
            failure.into()
        }
    })?;

    let body: ResolveBody = read_json(response, ACTIVITY).await?;
    let repo = body
        .repo
        .map(|repo| {
            repo_did_from_uri(&repo.uri)
                .map(|did| RepoRef {
                    did: did.to_string(),
                    knot: repo.knot,
                })
                .ok_or_else(|| Error::ApiResponse {
                    activity: ACTIVITY,
                    message: format!("`{}` is not a repo URI", repo.uri),
                })
        })
        .transpose()?;
    Ok(Actor {
        did: body.actor.did,
        handle: body.actor.handle,
        pds: body.actor.pds.as_deref().map(pds_base),
        repo,
    })
}

/// The PDS URL ready for `/xrpc/…` paths: some PDSes are reported with a trailing slash, and a
/// doubled slash gets a 404.
fn pds_base(pds: &str) -> String {
    pds.trim_end_matches('/').to_string()
}

pub(crate) async fn create_session(
    client: &Client,
    pds: &str,
    identifier: &str,
    password: &str,
) -> Result<Session, Error> {
    const ACTIVITY: &str = "logging in";
    let response = client
        .post(format!("{pds}/xrpc/com.atproto.server.createSession"))
        .json(&serde_json::json!({"identifier": identifier, "password": password}))
        .send()
        .await;
    let response = check(response, ACTIVITY).await.map_err(|failure| {
        if failure.status == Some(StatusCode::UNAUTHORIZED)
            || failure.code.as_deref() == Some("AuthenticationRequired")
        {
            Error::Login {
                identifier: identifier.to_string(),
                message: "the identifier or app password was rejected".to_string(),
            }
        } else {
            failure.into()
        }
    })?;

    let body: SessionBody = read_json(response, ACTIVITY).await?;
    Ok(Session {
        did: body.did,
        pds: pds.to_string(),
        access_jwt: body.access_jwt,
    })
}

/// Service-auth tokens are single-use, so mint one per call.
pub(crate) async fn service_token(
    client: &Client,
    session: &Session,
    aud: &str,
    lxm: &str,
) -> Result<String, Error> {
    const ACTIVITY: &str = "requesting a service token";
    let exp = (OffsetDateTime::now_utc().unix_timestamp() + 60).to_string();
    let response = client
        .get(format!(
            "{}/xrpc/com.atproto.server.getServiceAuth",
            session.pds
        ))
        .bearer_auth(&session.access_jwt)
        .query(&[("aud", aud), ("lxm", lxm), ("exp", &exp)])
        .send()
        .await;
    let response = check(response, ACTIVITY).await?;

    Ok(read_json::<TokenBody>(response, ACTIVITY).await?.token)
}

pub(crate) async fn upload_blob(
    client: &Client,
    knot: &str,
    token: &str,
    bytes: Vec<u8>,
) -> Result<Value, Error> {
    const ACTIVITY: &str = "uploading a release asset";
    let response = client
        .post(format!("https://{knot}/xrpc/com.atproto.repo.uploadBlob"))
        .bearer_auth(token)
        .header("Content-Type", "application/octet-stream")
        .body(bytes)
        .send()
        .await;
    let response = check(response, ACTIVITY).await.map_err(|failure| {
        if failure.status == Some(StatusCode::PAYLOAD_TOO_LARGE)
            || failure.code.as_deref() == Some("BlobTooLarge")
        {
            Error::TooLarge {
                message: failure.error.err,
            }
        } else {
            failure.into()
        }
    })?;

    Ok(read_json::<BlobBody>(response, ACTIVITY).await?.blob)
}

pub(crate) async fn create_artifact(
    client: &Client,
    knot: &str,
    token: &str,
    repo_did: &str,
    record: &ArtifactRecord<'_>,
) -> Result<CreatedRecord, Error> {
    const ACTIVITY: &str = "recording a release asset";
    let response = client
        .post(format!("https://{knot}/xrpc/com.atproto.repo.createRecord"))
        .bearer_auth(token)
        .json(&serde_json::json!({
            "repo": repo_did,
            "collection": ARTIFACT_COLLECTION,
            "record": record,
        }))
        .send()
        .await;
    let response = check(response, ACTIVITY).await?;

    read_json(response, ACTIVITY).await
}

pub(crate) async fn delete_record(
    client: &Client,
    knot: &str,
    token: &str,
    record: &CreatedRecord,
) -> Result<(), Error> {
    const ACTIVITY: &str = "deleting a release asset";
    let at_uri = &record.uri;
    let mut parts = at_uri.strip_prefix("at://").unwrap_or_default().split('/');
    let (Some(repo), Some(collection), Some(rkey)) = (parts.next(), parts.next(), parts.next())
    else {
        return Err(Error::ApiResponse {
            activity: ACTIVITY,
            message: format!("`{at_uri}` is not a record URI"),
        });
    };
    let response = client
        .post(format!("https://{knot}/xrpc/com.atproto.repo.deleteRecord"))
        .bearer_auth(token)
        // Knots refuse a delete without `swapRecord`.
        .json(&serde_json::json!({
            "repo": repo,
            "collection": collection,
            "rkey": rkey,
            "swapRecord": record.cid,
        }))
        .send()
        .await;
    check(response, ACTIVITY).await?;
    Ok(())
}

/// Whether Tangled can see the tag yet; the appview lags behind pushes.
pub(crate) async fn tag_visible(client: &Client, repo_did: &str, tag: &str) -> Result<bool, Error> {
    let response = client
        .get(format!("{APPVIEW}/xrpc/org.tangled.temp.git.getRef"))
        .query(&[("repo", repo_did), ("ref", &format!("refs/tags/{tag}"))])
        .send()
        .await;
    match check(response, "checking for a pushed tag").await {
        Ok(_) => Ok(true),
        Err(failure) if failure.code.as_deref() == Some("RefNotFound") => Ok(false),
        Err(failure) => Err(failure.into()),
    }
}

pub(crate) fn now_rfc3339() -> Result<String, Error> {
    OffsetDateTime::now_utc()
        .format(&Rfc3339)
        .map_err(|err| Error::ApiResponse {
            activity: "formatting a timestamp",
            message: err.to_string(),
        })
}

#[derive(Serialize)]
pub(crate) struct ArtifactRecord<'a> {
    #[serde(rename = "$type")]
    record_type: &'static str,
    subject: Subject<'a>,
    name: &'a str,
    artifact: &'a Value,
    #[serde(rename = "createdAt")]
    created_at: String,
}

#[derive(Serialize)]
struct Subject<'a> {
    #[serde(rename = "$type")]
    subject_type: &'static str,
    oid: &'a str,
}

impl<'a> ArtifactRecord<'a> {
    pub(crate) fn new(
        subject_oid: &'a str,
        name: &'a str,
        blob: &'a Value,
        created_at: String,
    ) -> Self {
        Self {
            record_type: ARTIFACT_COLLECTION,
            subject: Subject {
                subject_type: "org.tangled.git.oid",
                oid: subject_oid,
            },
            name,
            artifact: blob,
            created_at,
        }
    }
}

pub(crate) fn repo_did_from_uri(at_uri: &str) -> Option<&str> {
    at_uri.strip_prefix("at://")?.split('/').next()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn artifact_record_has_exactly_the_lexicon_fields() {
        let blob = serde_json::json!({"$type": "blob", "ref": {"$link": "bafkreiexample"}, "mimeType": "application/gzip", "size": 3});
        let record = ArtifactRecord::new(
            "0123abcd",
            "knope.tgz",
            &blob,
            "2026-01-01T00:00:00Z".into(),
        );
        assert_eq!(
            serde_json::to_value(&record).unwrap(),
            serde_json::json!({
                "$type": "org.tangled.repo.artifact",
                "subject": {"$type": "org.tangled.git.oid", "oid": "0123abcd"},
                "name": "knope.tgz",
                "artifact": blob,
                "createdAt": "2026-01-01T00:00:00Z",
            })
        );
    }

    #[test]
    fn pds_base_drops_trailing_slashes() {
        assert_eq!(
            pds_base("https://pds.example.com/"),
            "https://pds.example.com"
        );
        assert_eq!(
            pds_base("https://pds.example.com"),
            "https://pds.example.com"
        );
    }

    #[test]
    fn repo_did_comes_from_the_manifest_uri() {
        assert_eq!(
            repo_did_from_uri(
                "at://did:plc:bbbbbbbbbbbbbbbbbbbbbbbb/org.tangled.repo.manifest/self"
            ),
            Some("did:plc:bbbbbbbbbbbbbbbbbbbbbbbb")
        );
        assert_eq!(repo_did_from_uri("not-an-at-uri"), None);
    }
}
