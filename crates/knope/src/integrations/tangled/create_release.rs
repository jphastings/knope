use std::collections::HashSet;

use knope_config::{AssetNameError, Assets};
use miette::Diagnostic;
use relative_path::RelativePathBuf;
use tracing::info;

use super::{
    api,
    remote::{names_repo, parse_remote},
    tag_message,
};
use crate::{
    config,
    integrations::{git, resolve_assets},
    state::{self, RunType},
};

const MAX_ARTIFACT_BYTES: u64 = 50 * 1024 * 1024;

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
        RunType::Real(_) => Err(Error::RealRunNotImplemented),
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
    match remote {
        Some((remote, _)) => info!("Would push tag {tag} to remote {remote}"),
        None => info!(
            "Would push tag {tag} to the Tangled remote for {}/{}",
            config.owner, config.repo
        ),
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
    #[error("Releasing to Tangled is not implemented yet")]
    #[diagnostic(code(tangled::real_run_not_implemented))]
    RealRunNotImplemented,
}
