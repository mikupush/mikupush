// Miku Push! is a simple, lightweight, and open-source WeTransfer alternative for desktop.
// Copyright (C) 2025  Miku Push! Team
//
// This program is free software: you can redistribute it and/or modify
// it under the terms of the GNU General Public License as published by
// the Free Software Foundation, either version 3 of the License, or
// (at your option) any later version.
//
// This program is distributed in the hope that it will be useful,
// but WITHOUT ANY WARRANTY; without even the implied warranty of
// MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
// GNU General Public License for more details.
//
// You should have received a copy of the GNU General Public License
// along with this program.  If not, see <https://www.gnu.org/licenses/>.

use super::icon::download_server_icon;
use super::{SERVER_REQUEST_TIMEOUT, Server, ServerRepository};
use crate::client::Client;
use crate::database::DbPool;
use log::warn;
use std::time::Duration;
use tauri::AppHandle;
use tokio::task::spawn_blocking;
use tokio::time::{self, MissedTickBehavior};

const SERVER_REFRESH_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);

/// Starts one background task that refreshes saved metadata at startup and every 24 hours.
pub(crate) fn start_server_refresh(app_handle: AppHandle, db: DbPool) {
    tauri::async_runtime::spawn(async move {
        let mut timer = time::interval(SERVER_REFRESH_INTERVAL);
        timer.set_missed_tick_behavior(MissedTickBehavior::Skip);

        loop {
            timer.tick().await;
            refresh_saved_servers(&app_handle, &db).await;
        }
    });
}

async fn refresh_saved_servers(app_handle: &AppHandle, db: &DbPool) {
    let read_pool = db.clone();
    let servers = spawn_blocking(move || ServerRepository::new(read_pool).find_all())
        .await
        .map_err(|err| err.to_string())
        .and_then(|result| result.map_err(|err| err.to_string()));

    let servers = match servers {
        Ok(servers) => servers,
        Err(err) => {
            warn!("unable to load saved servers for metadata refresh: {}", err);
            return;
        }
    };

    for server in servers {
        if let Err(err) = refresh_server(app_handle, db, server).await {
            warn!("unable to refresh server metadata: {}", err);
        }
    }
}

async fn refresh_server(app_handle: &AppHandle, db: &DbPool, server: Server) -> Result<(), String> {
    let id = server.id;
    let previous_name = server.name.clone();
    let previous_icon = server.icon.clone();
    let client = Client::new(server);
    let info = time::timeout(SERVER_REQUEST_TIMEOUT, client.server_info())
        .await
        .map_err(|err| format!("{id}: server info request: {err}"))?
        .map_err(|err| format!("{id}: unable to get server info: {err}"))?;
    let icon = download_server_icon(app_handle, id, &client)
        .await
        .map_err(|err| format!("{id}: unable to refresh server icon: {err}"))?;

    if info.name == previous_name && icon == previous_icon {
        return Ok(());
    }

    let write_pool = db.clone();
    spawn_blocking(move || {
        ServerRepository::new(write_pool).update_metadata(id, &info.name, icon.as_deref())
    })
    .await
    .map_err(|err| format!("{id}: metadata database task failed: {err}"))?
    .map_err(|err| format!("{id}: unable to save server metadata: {err}"))
}
