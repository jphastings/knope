pub(crate) mod api;
mod create_release;
pub(crate) mod identifier;
pub(crate) mod remote;

pub(crate) use create_release::{Error as CreateReleaseError, check_assets, create_release};

use super::http::Client;
use crate::{
    app_config::{get_or_prompt_for_tangled_app_password, get_or_prompt_for_tangled_identifier},
    state,
};

pub(crate) async fn log_in(
    state: state::Tangled,
    client: Client,
) -> Result<(api::Session, Client), api::Error> {
    match state {
        state::Tangled::LoggedIn { session, client } => Ok((session, client)),
        state::Tangled::New => {
            let identifier: identifier::Identifier =
                get_or_prompt_for_tangled_identifier()?.parse()?;
            let identifier = identifier.to_string();
            let pds = api::resolve_actor(&client, &identifier, None)
                .await
                .map_err(|err| match err {
                    api::Error::NotFound { .. } => api::Error::Login {
                        identifier: identifier.clone(),
                        message: "no such account".to_string(),
                    },
                    err => err,
                })?
                .pds
                .ok_or_else(|| api::Error::Login {
                    identifier: identifier.clone(),
                    message: "no PDS is listed for this account".to_string(),
                })?;
            let password = get_or_prompt_for_tangled_app_password()?;
            let session = api::create_session(&client, &pds, &identifier, &password).await?;
            Ok((session, client))
        }
    }
}

/// The annotation of a release tag: the release name, then its notes verbatim.
pub(crate) fn tag_message(name: &str, notes: &str) -> String {
    let notes = notes.trim();
    if notes.is_empty() {
        name.to_string()
    } else {
        format!("{name}\n\n{notes}")
    }
}

#[cfg(test)]
mod tests {
    use super::tag_message;

    #[test]
    fn tag_message_is_name_then_notes() {
        assert_eq!(
            tag_message("knope 1.2.0 (2026-01-01)", "  \n"),
            "knope 1.2.0 (2026-01-01)"
        );
        assert_eq!(
            tag_message("1.2.0", "\n### Features\n\n- New\n"),
            "1.2.0\n\n### Features\n\n- New"
        );
    }

    #[test]
    fn tag_message_keeps_markdown_headings() {
        assert!(
            tag_message("1.2.0", "## Features\n# Not a comment")
                .ends_with("## Features\n# Not a comment")
        );
    }
}
