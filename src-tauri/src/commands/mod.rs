macro_rules! tauri_cmds {
    () => {};

    (@hydrate false $engine:expr) => {};
    (@hydrate true $engine:expr) => {
        crate::spawn_workshop_hydration($engine);
    };

    (@exec blocking $name:ident $detail:ident $summary:ident $state:ident |$engine:ident| $body:expr) => {
        crate::commands::audited_blocking(
            stringify!($name),
            $detail,
            $summary,
            &$state,
            move |$engine| $body,
        )
        .await
    };
    (@exec sync $name:ident $detail:ident $summary:ident $state:ident |$engine:ident| $body:expr) => {
        crate::commands::audited_sync(
            stringify!($name),
            $detail,
            $summary,
            &$state,
            |$engine| $body,
        )
        .await
    };
    (@exec async $name:ident $detail:ident $summary:ident $state:ident |$engine:ident| $body:expr) => {{
        let $engine = &$state.engine;
        crate::audit::audited(stringify!($name), $detail, $summary, $body).await
    }};

    (@plain_exec blocking $state:ident |$engine:ident| $body:expr) => {
        crate::commands::run_engine_blocking(&$state, move |$engine| $body).await
    };
    (@plain_exec sync $state:ident |$engine:ident| $body:expr) => {{
        let $engine = &$state.engine;
        $body
    }};
    (@plain_exec async $state:ident |$engine:ident| $body:expr) => {{
        let $engine = &$state.engine;
        $body.await
    }};

    (
        @emit $kind:ident $name:ident ($($arg:ident: $arg_ty:ty),*) $ret:ty
        [$detail:expr] [$summary:expr] [$hydrate:ident]
        |$engine:ident| $body:expr
    ) => {
        #[tauri::command]
        pub async fn $name(
            $($arg: $arg_ty,)*
            state: tauri::State<'_, crate::TauriState>,
        ) -> Result<$ret, l4a_protocol::DesktopError> {
            let __detail: String = $detail;
            let __summary: fn(&$ret) -> String = $summary;
            let result =
                tauri_cmds!(@exec $kind $name __detail __summary state |$engine| $body)?;
            tauri_cmds!(@hydrate $hydrate &state.engine);
            Ok(result)
        }
    };

    (
        @opts $kind:ident $name:ident ($($arg:ident: $arg_ty:ty),*) $ret:ty
        [$detail:expr] [$summary:expr] [$hydrate:ident]
        detail: $new_detail:expr, $($rest:tt)*
    ) => {
        tauri_cmds!(@opts $kind $name ($($arg: $arg_ty),*) $ret
            [$new_detail] [$summary] [$hydrate] $($rest)*
        );
    };
    (
        @opts $kind:ident $name:ident ($($arg:ident: $arg_ty:ty),*) $ret:ty
        [$detail:expr] [$summary:expr] [$hydrate:ident]
        detail: $new_detail:expr => |$engine:ident| $body:expr; $($rest:tt)*
    ) => {
        tauri_cmds!(@emit $kind $name ($($arg: $arg_ty),*) $ret
            [$new_detail] [$summary] [$hydrate] |$engine| $body
        );
        tauri_cmds!($($rest)*);
    };
    (
        @opts $kind:ident $name:ident ($($arg:ident: $arg_ty:ty),*) $ret:ty
        [$detail:expr] [$summary:expr] [$hydrate:ident]
        summary: $new_summary:expr, $($rest:tt)*
    ) => {
        tauri_cmds!(@opts $kind $name ($($arg: $arg_ty),*) $ret
            [$detail] [$new_summary] [$hydrate] $($rest)*
        );
    };
    (
        @opts $kind:ident $name:ident ($($arg:ident: $arg_ty:ty),*) $ret:ty
        [$detail:expr] [$summary:expr] [$hydrate:ident]
        summary: $new_summary:expr => |$engine:ident| $body:expr; $($rest:tt)*
    ) => {
        tauri_cmds!(@emit $kind $name ($($arg: $arg_ty),*) $ret
            [$detail] [$new_summary] [$hydrate] |$engine| $body
        );
        tauri_cmds!($($rest)*);
    };
    (
        @opts $kind:ident $name:ident ($($arg:ident: $arg_ty:ty),*) $ret:ty
        [$detail:expr] [$summary:expr] [$hydrate:ident]
        hydrate, $($rest:tt)*
    ) => {
        tauri_cmds!(@opts $kind $name ($($arg: $arg_ty),*) $ret
            [$detail] [$summary] [true] $($rest)*
        );
    };
    (
        @opts $kind:ident $name:ident ($($arg:ident: $arg_ty:ty),*) $ret:ty
        [$detail:expr] [$summary:expr] [$hydrate:ident]
        hydrate => |$engine:ident| $body:expr; $($rest:tt)*
    ) => {
        tauri_cmds!(@emit $kind $name ($($arg: $arg_ty),*) $ret
            [$detail] [$summary] [true] |$engine| $body
        );
        tauri_cmds!($($rest)*);
    };
    (
        @opts $kind:ident $name:ident ($($arg:ident: $arg_ty:ty),*) $ret:ty
        [$detail:expr] [$summary:expr] [$hydrate:ident]
        => |$engine:ident| $body:expr; $($rest:tt)*
    ) => {
        tauri_cmds!(@emit $kind $name ($($arg: $arg_ty),*) $ret
            [$detail] [$summary] [$hydrate] |$engine| $body
        );
        tauri_cmds!($($rest)*);
    };

    (
        plain $kind:ident $name:ident($($arg:ident: $arg_ty:ty),* $(,)?) -> $ret:ty
        => |$engine:ident| $body:expr;
        $($rest:tt)*
    ) => {
        #[tauri::command]
        pub async fn $name(
            $($arg: $arg_ty,)*
            state: tauri::State<'_, crate::TauriState>,
        ) -> Result<$ret, l4a_protocol::DesktopError> {
            tauri_cmds!(@plain_exec $kind state |$engine| $body).map_err(Into::into)
        }
        tauri_cmds!($($rest)*);
    };

    (
        $kind:ident $name:ident($($arg:ident: $arg_ty:ty),* $(,)?) -> $ret:ty,
        $($rest:tt)*
    ) => {
        tauri_cmds!(@opts $kind $name ($($arg: $arg_ty),*) $ret
            [String::new()] [crate::audit::no_summary] [false]
            $($rest)*
        );
    };
    (
        $kind:ident $name:ident($($arg:ident: $arg_ty:ty),* $(,)?) -> $ret:ty
        => |$engine:ident| $body:expr;
        $($rest:tt)*
    ) => {
        tauri_cmds!(@emit $kind $name ($($arg: $arg_ty),*) $ret
            [String::new()] [crate::audit::no_summary] [false] |$engine| $body
        );
        tauri_cmds!($($rest)*);
    };
}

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
