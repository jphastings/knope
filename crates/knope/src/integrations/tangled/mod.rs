pub(crate) mod api;
pub(crate) mod identifier;
pub(crate) mod remote;

use super::http::{Client, http_client};
use crate::{
    app_config::{
        self, get_or_prompt_for_tangled_app_password, get_or_prompt_for_tangled_identifier,
    },
    state,
};

pub(crate) async fn log_in(state: state::Tangled) -> Result<(api::Session, Client), api::Error> {
    match state {
        state::Tangled::LoggedIn { session, client } => Ok((session, client)),
        state::Tangled::New => {
            let client = http_client(None).map_err(app_config::Error::from)?;
            let identifier: identifier::Identifier =
                get_or_prompt_for_tangled_identifier()?.parse()?;
            let identifier = identifier.to_string();
            let pds = api::resolve_actor(&client, &identifier, None)
                .await?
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
