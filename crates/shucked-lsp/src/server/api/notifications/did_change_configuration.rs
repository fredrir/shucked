use lsp_types as types;
use lsp_types::notification as notif;

use crate::server::Result;
use crate::server::api::LSPResult;
use crate::session::{Client, Session};

pub(crate) struct DidChangeConfiguration;

impl super::super::traits::NotificationHandler for DidChangeConfiguration {
    type NotificationType = notif::DidChangeConfiguration;
}

impl super::super::traits::SyncNotificationHandler for DidChangeConfiguration {
    fn run(
        session: &mut Session,
        client: &Client,
        params: types::DidChangeConfigurationParams,
    ) -> Result<()> {
        let all_options = crate::session::AllOptions::from_value(params.settings);
        let global_settings = all_options.global.into_settings(client.clone());
        session.update_configuration(global_settings.options().clone(), all_options.workspace);
        session.schedule_all_diagnostics();
        // Editors keep showing the hints they already have until told to ask again.
        if session.resolved_client_capabilities().inlay_hint_refresh {
            client
                .send_request::<types::request::InlayHintRefreshRequest>(session, (), |_, _, ()| {})
                .with_failure_code(lsp_server::ErrorCode::InternalError)?;
        }
        Ok(())
    }
}
