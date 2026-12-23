//! AiChat - server-side in-game AI chat bridge for Horizon.
//!
//! Players wake the bot with `@豆包 ...` in public chat (original message is
//! kept) or `/msg 豆包 ...` (`/tell`, `/w`; the original command is cancelled).
//! The mod identifies the caller with server-authoritative permission data,
//! takes a first-person view-frustum snapshot, writes a request to the
//! world-data file bridge, shows a thinking animation on the action bar, and
//! delivers the gateway's reply back to public chat or privately.

mod config;
mod frustum;
mod json;
mod state;

use mod_api::{
    Config, ConfigKind, ConfigLoadingEvent, ConfigReloadingEvent, Flow, HostSide,
    PlayerCommandEvent, PlayerLoggedOutEvent, RegisterConfigsEvent, ServerChatEvent, ServerHost,
    ServerTickEvent, ServerTickPhase,
};

#[derive(Default)]
struct Mod;

#[mod_api::horizon_mod]
impl mod_api::Hooks for Mod {
    fn register_configs(&self, _host: HostSide, event: &mut RegisterConfigsEvent<'_>) {
        event.configs.push(
            Config::new("ai_chat", ConfigKind::Common, config::default_config_text())
                .file(config::CONFIG_FILE),
        );
    }

    fn config_loading(&self, _host: HostSide, event: &mut ConfigLoadingEvent<'_>) {
        if event.config.mod_id == "ai_chat" {
            state::apply_config_text(&event.config.text, false);
        }
    }

    fn config_reloading(&self, _host: HostSide, event: &mut ConfigReloadingEvent<'_>) {
        if event.config.mod_id == "ai_chat" {
            state::apply_config_text(&event.config.text, true);
        }
    }

    fn server_tick(&self, host: &mut dyn ServerHost, event: &mut ServerTickEvent<'_>) {
        if matches!(
            event.phase,
            ServerTickPhase::ServerTickStart {
                world_running: true,
                ..
            }
        ) {
            state::advance_clock();
            state::on_server_tick(host);
        }
    }

    fn server_chat(&self, _host: &mut dyn ServerHost, event: &mut ServerChatEvent<'_>) -> Flow {
        state::on_server_chat(event);
        Flow::Continue
    }

    fn player_command(
        &self,
        _host: &mut dyn ServerHost,
        event: &mut PlayerCommandEvent<'_>,
    ) -> Flow {
        if state::on_player_command(event) {
            Flow::Cancel
        } else {
            Flow::Continue
        }
    }

    fn player_logged_out(&self, host: &mut dyn ServerHost, event: &mut PlayerLoggedOutEvent<'_>) {
        state::on_player_left(host, event.player);
    }
}
