//! Integration tests for releasing to Tangled.
//!
//! These push a branch, a release tag and artifact records to a real public test repo. Each test
//! deletes the test tag and artifacts before it starts and again when it finishes.

// Reading a missing key from a `serde_json::Value` gives `Null`; it doesn't panic.
#![allow(clippy::panic, clippy::indexing_slicing)]

use std::{
    path::Path,
    process::{Command, Output},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use reqwest::{Client, StatusCode};
use serde_json::{Value, json};
use tokio::sync::Mutex;

use super::integration_helpers::{push_branch, redact_url_credentials};

const APPVIEW: &str = "https://api.tangled.org";
const ARTIFACT_COLLECTION: &str = "org.tangled.repo.artifact";
const BRANCH: &str = "integration-test-release";
const TAG: &str = "v0.1.0";
const ASSET: &str = "knope-test.txt";

/// The tests all release the same tag to the same repo, so they mustn't overlap.
static TEST_REPO: Mutex<()> = Mutex::const_new(());

struct TangledEnv {
    identifier: String,
    app_password: String,
    owner: String,
    repo: String,
}

fn tangled_env() -> TangledEnv {
    let var = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("{name} must be set"));
    TangledEnv {
        identifier: var("KNOPE_INTEGRATION_TANGLED_IDENTIFIER"),
        app_password: var("KNOPE_INTEGRATION_TANGLED_APP_PASSWORD"),
        owner: var("KNOPE_INTEGRATION_TANGLED_OWNER"),
        repo: var("KNOPE_INTEGRATION_TANGLED_REPO"),
    }
}

fn http_client() -> Client {
    Client::builder()
        .user_agent("Knope")
        .timeout(Duration::from_secs(30))
        .build()
        .expect("Failed to build HTTP client")
}

fn git(dir: &Path, args: &[&str]) -> Output {
    Command::new("git")
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .current_dir(dir)
        .output()
        .expect("Failed to run git command")
}

fn assert_git(dir: &Path, args: &[&str]) {
    let output = git(dir, args);
    assert!(
        output.status.success(),
        "git {} failed:\nstdout: {}\nstderr: {}",
        args.join(" "),
        redact_url_credentials(&String::from_utf8_lossy(&output.stdout)),
        redact_url_credentials(&String::from_utf8_lossy(&output.stderr))
    );
}

/// Set `origin`'s URL without including it in any panic message, so that
/// tokens embedded in the URL are not leaked into test logs.
fn set_git_remote(dir: &Path, remote_url: &str) {
    let output = Command::new("git")
        .args(["remote", "set-url", "origin", remote_url])
        .current_dir(dir)
        .output()
        .expect("Failed to run git remote set-url");
    assert!(output.status.success(), "git remote set-url failed");
}

/// Send a request and return its JSON body. A panic shows an error response's body, but never a
/// successful one's, which may hold a token.
async fn json(request: reqwest::RequestBuilder, what: &str) -> Value {
    let response = request
        .send()
        .await
        .unwrap_or_else(|err| panic!("{what} failed: {err}"));
    let status = response.status();
    let body = response
        .text()
        .await
        .unwrap_or_else(|err| panic!("{what} gave an unreadable body: {err}"));
    assert!(
        status.is_success(),
        "{what} was refused with {status}: {body}"
    );
    serde_json::from_str(&body)
        .unwrap_or_else(|err| panic!("{what} returned unexpected JSON: {err}"))
}

fn has_local_tag(dir: &Path) -> bool {
    String::from_utf8_lossy(&git(dir, &["tag", "--list"]).stdout)
        .lines()
        .any(|tag| tag == TAG)
}

#[derive(Debug)]
struct Artifact {
    uri: String,
    cid: String,
    subject_oid: String,
}

async fn resolve_actor(client: &Client, identifier: &str, repo: Option<&str>) -> Value {
    let mut query = vec![("identifier", identifier)];
    query.extend(repo.map(|repo| ("name", repo)));
    json(
        client
            .get(format!(
                "{APPVIEW}/xrpc/org.tangled.temp.identity.resolveActor"
            ))
            .query(&query),
        "resolveActor",
    )
    .await
}

/// The test repo on Tangled, with a session that can manage it.
struct TestRepo {
    client: Client,
    repo_did: String,
    knot: String,
    pds: String,
    access_jwt: String,
}

impl TestRepo {
    async fn connect(env: &TangledEnv) -> Self {
        let client = http_client();
        let resolved = resolve_actor(&client, &env.owner, Some(&env.repo)).await;
        let repo_did = resolved["repo"]["uri"]
            .as_str()
            .and_then(|uri| uri.strip_prefix("at://")?.split('/').next())
            .expect("resolveActor gave no repo URI")
            .to_string();
        let knot = resolved["repo"]["knot"]
            .as_str()
            .expect("resolveActor gave no knot")
            .to_string();
        let pds = resolve_actor(&client, &env.identifier, None).await["actor"]["pds"]
            .as_str()
            .expect("resolveActor gave no PDS")
            .trim_end_matches('/')
            .to_string();
        let session = json(
            client
                .post(format!("{pds}/xrpc/com.atproto.server.createSession"))
                .json(&json!({"identifier": env.identifier, "password": env.app_password})),
            "createSession",
        )
        .await;
        let access_jwt = session["accessJwt"]
            .as_str()
            .expect("createSession gave no accessJwt")
            .to_string();
        Self {
            client,
            repo_did,
            knot,
            pds,
            access_jwt,
        }
    }

    async fn service_token(&self, aud: &str, lxm: &str, lifetime_secs: u64) -> String {
        let exp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock is before 1970")
            .as_secs()
            + lifetime_secs;
        let body = json(
            self.client
                .get(format!(
                    "{}/xrpc/com.atproto.server.getServiceAuth",
                    self.pds
                ))
                .bearer_auth(&self.access_jwt)
                .query(&[("aud", aud), ("lxm", lxm), ("exp", &exp.to_string())]),
            "getServiceAuth",
        )
        .await;
        body["token"]
            .as_str()
            .expect("getServiceAuth gave no token")
            .to_string()
    }

    /// The repo's URL on its knot, without credentials.
    fn knot_url(&self) -> String {
        format!("https://{}/{}", self.knot, self.repo_did)
    }

    /// Point `origin` at the knot with a fresh push token, so the test needs only the app password.
    /// Call it before every push.
    async fn refresh_origin(&self, dir: &Path) {
        // The knot refuses push tokens that live over 300 s; leave room for clock skew.
        let token = self
            .service_token(
                &format!("did:web:{}", self.knot),
                "org.tangled.git.receivePack",
                240,
            )
            .await;
        set_git_remote(
            dir,
            &format!(
                "https://x-tangled-token:{token}@{}/{}",
                self.knot, self.repo_did
            ),
        );
    }

    /// The test asset's artifact records.
    async fn test_artifacts(&self) -> Vec<Artifact> {
        // shortcut: reads one page of 100 records; follow `cursor` if the test repo collects more.
        let body = json(
            self.client
                .get(format!(
                    "https://{}/xrpc/com.atproto.repo.listRecords",
                    self.knot
                ))
                .query(&[
                    ("repo", self.repo_did.as_str()),
                    ("collection", ARTIFACT_COLLECTION),
                    ("limit", "100"),
                ]),
            "listRecords",
        )
        .await;
        body["records"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|record| record["value"]["name"] == ASSET)
            .map(|record| {
                let text = |value: &Value| value.as_str().unwrap_or_default().to_string();
                Artifact {
                    uri: text(&record["uri"]),
                    cid: text(&record["cid"]),
                    subject_oid: text(&record["value"]["subject"]["oid"]),
                }
            })
            .collect()
    }

    async fn clean_up(&self, dir: &Path) {
        for artifact in self.test_artifacts().await {
            let rkey = artifact
                .uri
                .rsplit('/')
                .next()
                .expect("artifact URI has no rkey");
            let token = self
                .service_token(&self.repo_did, "com.atproto.repo.deleteRecord", 60)
                .await;
            json(
                self.client
                    .post(format!(
                        "https://{}/xrpc/com.atproto.repo.deleteRecord",
                        self.knot
                    ))
                    .bearer_auth(token)
                    .json(&json!({
                        "repo": self.repo_did,
                        "collection": ARTIFACT_COLLECTION,
                        "rkey": rkey,
                        "swapRecord": artifact.cid,
                    })),
                "deleteRecord",
            )
            .await;
        }
        self.refresh_origin(dir).await;
        // Fails when there's no remote tag, which is fine.
        git(dir, &["push", "origin", &format!(":refs/tags/{TAG}")]);
    }

    /// The tag as `api.tangled.org` shows it: the response status and JSON body.
    async fn get_ref(&self) -> (StatusCode, Value) {
        let response = self
            .client
            .get(format!("{APPVIEW}/xrpc/org.tangled.temp.git.getRef"))
            .query(&[
                ("repo", self.repo_did.as_str()),
                ("ref", &format!("refs/tags/{TAG}")),
            ])
            .send()
            .await
            .expect("getRef request failed");
        let status = response.status();
        (status, response.json().await.unwrap_or_default())
    }

    /// The tag once `api.tangled.org`'s mirror has caught up, or the last response if it never does.
    async fn wait_for_ref(&self) -> (StatusCode, Value) {
        let mut response = self.get_ref().await;
        for _ in 1..10 {
            if response.0.is_success() {
                break;
            }
            tokio::time::sleep(Duration::from_secs(3)).await;
            response = self.get_ref().await;
        }
        response
    }
}

/// A local repo for the test repo at version 0.1.0, with a changelog and one asset, whose branch
/// is pushed to Tangled.
async fn set_up(env: &TangledEnv, test_repo: &TestRepo) -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("Failed to create temp dir");
    let path = dir.path();

    assert_git(path, &["init", "-b", BRANCH]);
    assert_git(
        path,
        &["config", "user.email", "integration-test@knope.dev"],
    );
    assert_git(path, &["config", "user.name", "Knope Integration Test"]);
    assert_git(path, &["remote", "add", "origin", &test_repo.knot_url()]);

    let knope_toml = format!(
        r#"[package]
versioned_files = ["Cargo.toml"]
changelog = "CHANGELOG.md"

[[package.assets]]
path = "{ASSET}"

[[workflows]]
name = "release"

[[workflows.steps]]
type = "Release"

[tangled]
owner = "{owner}"
repo = "{repo}"
"#,
        owner = env.owner,
        repo = env.repo,
    );
    std::fs::write(path.join("knope.toml"), knope_toml).expect("Failed to write knope.toml");
    std::fs::write(
        path.join("Cargo.toml"),
        "[package]\nname = \"integration-test\"\nversion = \"0.1.0\"\n",
    )
    .expect("Failed to write Cargo.toml");
    std::fs::write(
        path.join("CHANGELOG.md"),
        "# Changelog\n\n## 0.1.0\n\n### Features\n\n- A feature to release\n",
    )
    .expect("Failed to write CHANGELOG.md");
    std::fs::write(path.join(ASSET), "Uploaded by knope's integration tests.\n")
        .expect("Failed to write the asset");
    assert_git(path, &["add", "."]);
    assert_git(path, &["commit", "-m", "chore: release"]);

    test_repo.clean_up(path).await;
    test_repo.refresh_origin(path).await;
    push_branch(path, BRANCH);
    dir
}

fn run_knope(dir: &Path, env: &TangledEnv, app_password: &str) -> (bool, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_knope"))
        .current_dir(dir)
        .env("TANGLED_IDENTIFIER", &env.identifier)
        .env("TANGLED_APP_PASSWORD", app_password)
        .env("GIT_TERMINAL_PROMPT", "0")
        .arg("release")
        .output()
        .expect("Failed to run knope");
    let log = redact_url_credentials(&format!(
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    ));
    (output.status.success(), log)
}

/// `knope release` pushes an annotated tag carrying the release notes, with the asset attached to
/// the tag object.
#[tokio::test]
#[ignore = "requires external service credentials"]
async fn tangled_release_workflow() {
    let _one_at_a_time = TEST_REPO.lock().await;
    let env = tangled_env();
    let test_repo = TestRepo::connect(&env).await;
    let dir = set_up(&env, &test_repo).await;

    test_repo.refresh_origin(dir.path()).await;
    let (succeeded, log) = run_knope(dir.path(), &env, &env.app_password);
    let (status, tag) = test_repo.wait_for_ref().await;
    let artifacts = test_repo.test_artifacts().await;
    test_repo.clean_up(dir.path()).await;

    assert!(succeeded, "knope release failed:\n{log}");
    assert!(status.is_success(), "getRef never found {TAG}: {tag}");
    let message = tag["annotation"]["message"].as_str().unwrap_or_default();
    let oid = tag["annotation"]["oid"].as_str().unwrap_or_default();
    assert!(message.starts_with("0.1.0"), "{tag}");
    assert!(message.contains("## Features"), "{tag}");
    assert!(
        artifacts
            .iter()
            .any(|artifact| !oid.is_empty() && artifact.subject_oid == oid),
        "no {ASSET} artifact on the tag object {oid}: {artifacts:?}"
    );
}

/// A failed login after tagging leaves no tag behind, locally or on Tangled.
#[tokio::test]
#[ignore = "requires external service credentials"]
async fn tangled_bad_app_password_leaves_nothing_behind() {
    let _one_at_a_time = TEST_REPO.lock().await;
    let env = tangled_env();
    let test_repo = TestRepo::connect(&env).await;
    let dir = set_up(&env, &test_repo).await;

    // A fresh token, so that a push knope shouldn't make couldn't fail for an expired one.
    test_repo.refresh_origin(dir.path()).await;
    let (succeeded, log) = run_knope(dir.path(), &env, "bad-password");
    let local_tag = has_local_tag(dir.path());
    let (_, remote_tag) = test_repo.get_ref().await;
    test_repo.clean_up(dir.path()).await;

    assert!(
        !succeeded,
        "knope release should fail with a bad app password:\n{log}"
    );
    assert!(
        log.contains("tangled::login"),
        "knope release should fail at login, after tagging:\n{log}"
    );
    assert!(!local_tag, "{TAG} was left behind locally");
    assert_eq!(remote_tag["error"], "RefNotFound", "{remote_tag}");
}

/// A release that fails after uploading its asset deletes the artifact and the local tag.
#[tokio::test]
#[ignore = "requires external service credentials"]
async fn tangled_failed_push_rolls_back_uploaded_artifacts() {
    let _one_at_a_time = TEST_REPO.lock().await;
    let env = tangled_env();
    let test_repo = TestRepo::connect(&env).await;
    let dir = set_up(&env, &test_repo).await;

    // The tokenless knot URL still names the repo, but git has no credentials for it (and no
    // helper to ask), so knope uploads the asset and then fails to push the tag (`git::push`).
    assert_git(
        dir.path(),
        &["remote", "set-url", "origin", &test_repo.knot_url()],
    );
    assert_git(dir.path(), &["config", "credential.helper", ""]);
    let (succeeded, log) = run_knope(dir.path(), &env, &env.app_password);
    let local_tag = has_local_tag(dir.path());
    let artifacts = test_repo.test_artifacts().await;
    let (_, remote_tag) = test_repo.get_ref().await;
    test_repo.clean_up(dir.path()).await;

    assert!(!succeeded, "knope release should fail:\n{log}");
    assert!(
        log.contains("git::push"),
        "knope release should fail at the push, after uploading:\n{log}"
    );
    assert!(!local_tag, "{TAG} was left behind locally");
    assert!(
        artifacts.is_empty(),
        "uploaded artifacts were left behind: {artifacts:?}"
    );
    assert_eq!(remote_tag["error"], "RefNotFound", "{remote_tag}");
}
