use std::{collections::HashSet, time::Duration};

use knope_config::{AssetNameError, Assets};
use miette::Diagnostic;
use relative_path::RelativePathBuf;
use tracing::{info, warn};

use super::{
    api, log_in,
    remote::{RepoIdentity, names_repo, parse_remote},
    tag_message,
};
use crate::{
    app_config, config,
    integrations::{
        git,
        http::{Client, http_client},
        resolve_assets,
    },
    state::{self, RunType},
};

const MAX_ARTIFACT_BYTES: u64 = 50 * 1024 * 1024;
const TAG_CHECK_INTERVAL: Duration = Duration::from_secs(3);
const TAG_CHECK_ATTEMPTS: u32 = 10;

pub(crate) async fn create_release(
    name: &str,
    tag: &str,
    notes: &str,
    assets: Option<&Assets>,
    tangled_state: RunType<state::Tangled>,
    config: &config::Tangled,
) -> Result<state::Tangled, Error> {
    match tangled_state {
        RunType::DryRun(state) => {
            dry_run(name, tag, notes, assets, config)?;
            Ok(state)
        }
        RunType::Real(state) => publish(name, tag, notes, assets, state, config).await,
    }
}

/// Tag, upload the assets, then push the tag to the repo's remote; if any of that fails, undo
/// what was done.
async fn publish(
    name: &str,
    tag: &str,
    notes: &str,
    assets: Option<&Assets>,
    state: state::Tangled,
    config: &config::Tangled,
) -> Result<state::Tangled, Error> {
    let oid = git::create_annotated_tag(tag, &tag_message(name, notes))?;
    let connection = match Connection::open(state, config).await {
        Ok(connection) => connection,
        Err(err) => {
            delete_local_tag(tag);
            return Err(err);
        }
    };
    let mut created = Vec::new();
    let published = async {
        connection.upload_assets(&oid, assets, &mut created).await?;
        git::push_tag(&connection.remote, tag).map_err(Error::from)
    }
    .await;
    if let Err(err) = published {
        connection.delete_artifacts(&created).await;
        delete_local_tag(tag);
        return Err(err);
    }
    connection.wait_for_tag(tag).await;
    Ok(state::Tangled::LoggedIn {
        session: connection.session,
        client: connection.client,
    })
}

fn delete_local_tag(tag: &str) {
    if let Err(err) = git::delete_tag(tag) {
        warn!("Could not delete the local tag {tag}; delete it before releasing again: {err}");
    }
}

/// A logged-in client, the repo it publishes to, and the Git remote that points at that repo.
struct Connection {
    client: Client,
    session: api::Session,
    repo: RepoIdentity,
    remote: String,
}

impl Connection {
    async fn open(state: state::Tangled, config: &config::Tangled) -> Result<Self, Error> {
        let owner = config.owner.to_string();
        let repo_not_found = || Error::RepoNotFound {
            owner: owner.clone(),
            repo: config.repo.clone(),
        };
        let client = match &state {
            state::Tangled::LoggedIn { client, .. } => client.clone(),
            state::Tangled::New => {
                http_client(None).map_err(|err| api::Error::from(app_config::Error::from(err)))?
            }
        };
        let actor = api::resolve_actor(&client, &owner, Some(&config.repo))
            .await
            .map_err(|err| match err {
                api::Error::NotFound { .. } => repo_not_found(),
                err => err.into(),
            })?;
        let repo = actor.repo.ok_or_else(repo_not_found)?;
        let knot = repo.knot.ok_or_else(|| Error::NoKnot {
            repo: format!("{owner}/{}", config.repo),
        })?;
        let repo = RepoIdentity {
            owner_did: actor.did,
            owner_handle: actor.handle,
            repo: config.repo.clone(),
            repo_did: repo.did,
            knot,
        };
        let (remote, _) = git::remotes()
            .into_iter()
            .find(|(_, url)| parse_remote(url).is_some_and(|remote| repo.matches(&remote)))
            .ok_or_else(|| Error::NoMatchingRemote {
                owner,
                repo: config.repo.clone(),
            })?;
        let (session, client) = log_in(state, client).await?;
        Ok(Self {
            client,
            session,
            repo,
            remote,
        })
    }

    /// A fresh token for one call to the repo's knot.
    async fn token(&self, lxm: &str) -> Result<String, api::Error> {
        api::service_token(&self.client, &self.session, &self.repo.repo_did, lxm).await
    }

    /// Attach each asset to the tag object `oid`, recording each artifact in `created`.
    async fn upload_assets(
        &self,
        oid: &str,
        assets: Option<&Assets>,
        created: &mut Vec<api::CreatedRecord>,
    ) -> Result<(), Error> {
        let Some(assets) = assets else {
            return Ok(());
        };
        for asset in resolve_assets::<Error>(assets)? {
            let name = asset.name()?;
            let bytes = std::fs::read(asset.path.to_path("")).map_err(|source| {
                Error::CouldNotReadAssetFile {
                    path: asset.path.clone(),
                    source,
                }
            })?;
            let token = self.token("com.atproto.repo.uploadBlob").await?;
            let blob = api::upload_blob(&self.client, &self.repo.knot, &token, bytes)
                .await
                .map_err(|err| match err {
                    api::Error::TooLarge { message } => Error::AssetRejected {
                        name: name.clone(),
                        message,
                    },
                    err => err.into(),
                })?;
            let token = self.token("com.atproto.repo.createRecord").await?;
            let record = api::ArtifactRecord::new(oid, &name, &blob, api::now_rfc3339()?);
            created.push(
                api::create_artifact(
                    &self.client,
                    &self.repo.knot,
                    &token,
                    &self.repo.repo_did,
                    &record,
                )
                .await?,
            );
        }
        Ok(())
    }

    async fn delete_artifacts(&self, created: &[api::CreatedRecord]) {
        for record in created {
            let deleted = async {
                let token = self.token("com.atproto.repo.deleteRecord").await?;
                api::delete_record(&self.client, &self.repo.knot, &token, record).await
            }
            .await;
            if let Err(err) = deleted {
                warn!(
                    "Could not delete the Tangled artifact {}; delete it by hand: {err}",
                    record.uri
                );
            }
        }
    }

    async fn wait_for_tag(&self, tag: &str) {
        for _ in 0..TAG_CHECK_ATTEMPTS {
            match api::tag_visible(&self.client, &self.repo.repo_did, tag).await {
                Ok(true) => return,
                Ok(false) => tokio::time::sleep(TAG_CHECK_INTERVAL).await,
                Err(err) => {
                    warn!("Could not check that Tangled shows tag {tag}: {err}");
                    return;
                }
            }
        }
        warn!(
            "Tag {tag} is on Tangled but the web UI hasn't picked it up yet; any push to the repo will make it re-fetch"
        );
    }
}

/// Check one package's assets: they must exist, fit in an artifact and have distinct names.
pub(crate) fn check_assets(assets: &Assets) -> Result<(), Error> {
    let mut names = HashSet::new();
    for asset in resolve_assets::<Error>(assets)? {
        let name = asset.name()?;
        let size = std::fs::metadata(asset.path.to_path(""))
            .map_err(|source| Error::CouldNotReadAssetFile {
                path: asset.path.clone(),
                source,
            })?
            .len();
        if size > MAX_ARTIFACT_BYTES {
            return Err(Error::AssetTooLarge { name, size });
        }
        if !names.insert(name.clone()) {
            return Err(Error::DuplicateAssetName { name });
        }
    }
    Ok(())
}

fn dry_run(
    name: &str,
    tag: &str,
    notes: &str,
    assets: Option<&Assets>,
    config: &config::Tangled,
) -> Result<(), Error> {
    info!(
        "Would create tag {tag} on Tangled with message:\n{}",
        tag_message(name, notes)
    );

    if let Some(assets) = assets {
        info!("Would upload assets to Tangled:");
        for asset in resolve_assets::<Error>(assets)? {
            info!("- {} from {}", asset.name()?, asset.path);
        }
    }

    let remote = git::remotes().into_iter().find(|(_, url)| {
        parse_remote(url).is_some_and(|remote| names_repo(&remote, &config.owner, &config.repo))
    });
    if let Some((remote, _)) = remote {
        info!("Would push tag {tag} to remote {remote}");
    } else {
        info!(
            "Would push tag {tag} to the Tangled remote for {}/{}",
            config.owner, config.repo
        );
    }
    Ok(())
}

#[derive(Debug, Diagnostic, thiserror::Error)]
pub(crate) enum Error {
    #[error("Could not read asset file {path}: {source}")]
    #[diagnostic(
        code(tangled::could_not_read_asset_file),
        help(
            "This could be a permissions issue or the file may not exist relative to the current working directory."
        )
    )]
    CouldNotReadAssetFile {
        path: RelativePathBuf,
        source: std::io::Error,
    },
    #[error("Asset {name} is {size} bytes, which is too large for Tangled")]
    #[diagnostic(
        code(tangled::asset_too_large),
        help("Tangled artifacts are at most 50 MB; compress the file.")
    )]
    AssetTooLarge { name: String, size: u64 },
    #[error("More than one asset is named {name}")]
    #[diagnostic(
        code(tangled::duplicate_asset_name),
        help("Set distinct `name`s on the assets."),
        url("https://knope.tech/reference/config-file/packages/#assets")
    )]
    DuplicateAssetName { name: String },
    #[error(transparent)]
    #[diagnostic(
        code(tangled::asset_name_error),
        help("Try setting the `name` property of the asset manually"),
        url("https://knope.tech/reference/config-file/packages/#assets")
    )]
    AssetName(#[from] AssetNameError),
    #[error("Invalid glob pattern: {0}")]
    Pattern(#[from] glob::PatternError),
    #[error("Could not evaluate glob pattern: {0}")]
    Glob(#[from] glob::GlobError),
    #[error("Could not resolve asset path: {0}")]
    #[diagnostic(
        code(tangled::could_not_resolve_asset_path),
        help(
            "This could be a permissions issue or the file may not exist relative to the current working directory."
        )
    )]
    AssetPath(#[from] relative_path::FromPathError),
    #[error(transparent)]
    #[diagnostic(transparent)]
    Api(#[from] api::Error),
    #[error(transparent)]
    #[diagnostic(transparent)]
    Git(#[from] git::Error),
    #[error("Could not find the repo {owner}/{repo} on Tangled")]
    #[diagnostic(
        code(tangled::repo_not_found),
        help(
            "Check the `[tangled]` owner and repo in your knope config. Private repos aren't supported yet."
        ),
        url("https://knope.tech/reference/config-file/tangled/")
    )]
    RepoNotFound { owner: String, repo: String },
    #[error("Tangled doesn't say which knot hosts {repo}")]
    #[diagnostic(
        code(tangled::no_knot),
        help("Tangled has no knot recorded for this repo; check the repo on tangled.org.")
    )]
    NoKnot { repo: String },
    #[error("No Git remote points at {owner}/{repo} on Tangled")]
    #[diagnostic(
        code(tangled::no_matching_remote),
        help("Add a remote such as `https://tangled.org/{owner}/{repo}`."),
        url("https://knope.tech/reference/config-file/tangled/")
    )]
    NoMatchingRemote { owner: String, repo: String },
    #[error("Tangled refused the asset {name} as too large: {message}")]
    #[diagnostic(
        code(tangled::asset_rejected),
        help("The host limits upload size; try compressing the asset.")
    )]
    AssetRejected { name: String, message: String },
}
