mod addons;
mod filter;
mod game;
mod organization;
mod workshop;
mod workspace;

pub use addons::*;
pub use filter::*;
pub use game::*;
pub use organization::*;
pub use workshop::*;
pub use workspace::*;

use crate::audit::audited;
use crate::TauriState;
use l4a_core::{CoreError, L4aEngine};
use l4a_protocol::{AddonId, AddonSummary, DesktopError};
use std::io;
use tauri::State;

pub(super) async fn run_engine_blocking<T, F>(
    state: &State<'_, TauriState>,
    work: F,
) -> Result<T, CoreError>
where
    T: Send + 'static,
    F: FnOnce(&L4aEngine) -> Result<T, CoreError> + Send + 'static,
{
    let engine = state.engine.clone();
    tokio::task::spawn_blocking(move || work(&engine))
        .await
        .map_err(|err| CoreError::Io(io::Error::other(err)))?
}

pub(super) async fn audited_blocking<T, F>(
    op: &'static str,
    detail: String,
    summarize: fn(&T) -> String,
    state: &State<'_, TauriState>,
    work: F,
) -> Result<T, DesktopError>
where
    T: Send + 'static,
    F: FnOnce(&L4aEngine) -> Result<T, CoreError> + Send + 'static,
{
    audited(op, detail, summarize, run_engine_blocking(state, work)).await
}

pub(super) async fn audited_sync<T, E, F>(
    op: &'static str,
    detail: String,
    summarize: fn(&T) -> String,
    state: &State<'_, TauriState>,
    work: F,
) -> Result<T, DesktopError>
where
    E: Into<DesktopError>,
    F: FnOnce(&L4aEngine) -> Result<T, E>,
{
    audited(
        op,
        detail,
        summarize,
        std::future::ready(work(&state.engine)),
    )
    .await
}

/// Logs the number of affected addons and up to 20 of their IDs.
pub(super) fn ids_detail(ids: &[AddonId]) -> String {
    let shown: Vec<&str> = ids.iter().take(20).map(|id| id.0.as_str()).collect();
    let more = ids.len().saturating_sub(shown.len());
    if more > 0 {
        format!("count={} ids=[{}, …+{more}]", ids.len(), shown.join(", "))
    } else {
        format!("count={} ids=[{}]", ids.len(), shown.join(", "))
    }
}

pub(super) fn addon_summary(addon: &AddonSummary) -> String {
    format!(
        "addon_id={} file={:?} size={}",
        addon.id, addon.current_file_name, addon.file_size
    )
}
