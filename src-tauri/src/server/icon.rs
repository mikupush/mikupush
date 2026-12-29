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

use super::SERVER_REQUEST_TIMEOUT;
use crate::client::Client;
use crate::resources::ResourceType;
use tauri::AppHandle;
use tokio::time;
use uuid::Uuid;

pub(super) async fn download_server_icon(
    app_handle: &AppHandle,
    id: Uuid,
    client: &Client,
) -> Result<Option<String>, String> {
    let icon_response = time::timeout(SERVER_REQUEST_TIMEOUT, client.server_icon())
        .await
        .map_err(|err| format!("server icon request: {err}"))??;
    let Some((bytes, content_type)) = icon_response else {
        return Ok(None);
    };
    let extension = icon_extension(content_type.as_deref())
        .ok_or_else(|| format!("unsupported server icon content type: {content_type:?}"))?;

    let icons_dir = ResourceType::ServerIcon
        .dir_path(app_handle)
        .map_err(|err| format!("unable to locate server icon directory: {err}"))?;
    tokio::fs::create_dir_all(&icons_dir)
        .await
        .map_err(|err| format!("unable to create server icon directory: {err}"))?;

    let icon_file_name = format!("{id}{extension}");
    let icon_path = icons_dir.join(&icon_file_name);
    let temporary_path = icon_path.with_extension("tmp");
    // Write to a temporary file so readers always see a complete icon.
    if let Err(err) = write_server_icon(&temporary_path, &icon_path, bytes).await {
        let _ = tokio::fs::remove_file(&temporary_path).await;
        return Err(format!("unable to store server icon: {err}"));
    }

    Ok(Some(icon_file_name))
}

async fn write_server_icon(
    temporary_path: &std::path::Path,
    icon_path: &std::path::Path,
    bytes: Vec<u8>,
) -> std::io::Result<()> {
    tokio::fs::write(temporary_path, bytes).await?;
    tokio::fs::rename(temporary_path, icon_path).await
}

fn icon_extension(content_type: Option<&str>) -> Option<&str> {
    match content_type.unwrap_or("").split(';').next().unwrap_or("") {
        "image/png" => Some(".png"),
        "image/jpeg" => Some(".jpg"),
        "image/webp" => Some(".webp"),
        "image/gif" => Some(".gif"),
        "image/svg+xml" => Some(".svg"),
        _ => None,
    }
}
