#[macro_export]
#[doc(hidden)]
macro_rules! __snake_enum {
    ($($(#[$meta:meta])* pub enum $name:ident { $($body:tt)* })+) => {$(
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
        #[cfg_attr(test, derive(ts_rs::TS))]
        #[serde(rename_all = "snake_case")]
        pub enum $name { $($body)* }
    )+};
}
pub(crate) use __snake_enum as snake_enum;

pub mod desktop;
pub mod filter;
pub mod game;
pub mod ids;
pub mod mcp;
pub mod server;
#[cfg(feature = "rusqlite")]
pub mod sqlite;
pub mod workshop;

pub use desktop::*;
pub use filter::*;
pub use game::*;
pub use ids::*;
pub use mcp::*;
pub use server::*;
pub use workshop::*;

#[cfg(test)]
mod ts_export;

pub(crate) fn default_true() -> bool {
    true
}
