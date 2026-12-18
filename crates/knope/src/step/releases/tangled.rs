use knope_config::Assets;
use knope_versioning::{ReleaseTag, package, release_notes::Release};

pub(crate) use crate::integrations::tangled::CreateReleaseError as Error;
use crate::{config, integrations::tangled as api, state, state::RunType};

pub(crate) async fn release(
    release: &Release,
    state: RunType<state::Tangled>,
    config: &config::Tangled,
    assets: Option<&Assets>,
    tag: &ReleaseTag,
) -> Result<state::Tangled, Error> {
    let mut name = if let package::Name::Custom(package_name) = &release.package_name {
        format!("{package_name} ")
    } else {
        String::new()
    };
    name.push_str(&release.title);

    api::create_release(
        &name,
        tag.as_str(),
        release.notes.trim(),
        assets,
        state,
        config,
    )
    .await
}
