use anyhow::Result;
use backtrace::Backtrace;
use serde::{Deserialize, Serialize};
use settings_schema::SettingsSchema;
use std::{error::Error, fmt::Display};

pub const SERVER_IMPL_DBG_LABEL: &str = "SERVER IMPL";
pub const CLIENT_IMPL_DBG_LABEL: &str = "CLIENT IMPL";
pub const SERVER_CORE_DBG_LABEL: &str = "SERVER CORE";
pub const CLIENT_CORE_DBG_LABEL: &str = "CLIENT CORE";
pub const CONNECTION_DBG_LABEL: &str = "CONNECTION";
pub const SOCKETS_DBG_LABEL: &str = "SOCKETS";
pub const SERVER_GFX_DBG_LABEL: &str = "SERVER GFX";
pub const CLIENT_GFX_DBG_LABEL: &str = "CLIENT GFX";
pub const ENCODER_DBG_LABEL: &str = "ENCODER";
pub const DECODER_DBG_LABEL: &str = "DECODER";

#[macro_export]
macro_rules! dbg_server_impl {
    ($($args:tt)*) => {
        #[cfg(debug_assertions)]
        $crate::log::debug!(target: $crate::SERVER_IMPL_DBG_LABEL, $($args)*);
    };
}

#[macro_export]
macro_rules! dbg_client_impl {
    ($($args:tt)*) => {
        #[cfg(debug_assertions)]
        $crate::log::debug!(target: $crate::CLIENT_IMPL_DBG_LABEL, $($args)*);
    };
}

#[macro_export]
macro_rules! dbg_server_core {
    ($($args:tt)*) => {
        #[cfg(debug_assertions)]
        $crate::log::debug!(target: $crate::SERVER_CORE_DBG_LABEL, $($args)*);
    };
}

#[macro_export]
macro_rules! dbg_client_core {
    ($($args:tt)*) => {
        #[cfg(debug_assertions)]
        $crate::log::debug!(target: $crate::CLIENT_CORE_DBG_LABEL, $($args)*);
    };
}

#[macro_export]
macro_rules! dbg_connection {
    ($($args:tt)*) => {
        #[cfg(debug_assertions)]
        $crate::log::debug!(target: $crate::CONNECTION_DBG_LABEL, $($args)*);
    };
}

#[macro_export]
macro_rules! dbg_sockets {
    ($($args:tt)*) => {
        #[cfg(debug_assertions)]
        $crate::log::debug!(target: $crate::SOCKETS_DBG_LABEL, $($args)*);
    };
}

#[macro_export]
macro_rules! dbg_server_gfx {
    ($($args:tt)*) => {
        #[cfg(debug_assertions)]
        $crate::log::debug!(target: $crate::SERVER_GFX_DBG_LABEL, $($args)*);
    };
}

#[macro_export]
macro_rules! dbg_client_gfx {
    ($($args:tt)*) => {
        #[cfg(debug_assertions)]
        $crate::log::debug!(target: $crate::CLIENT_GFX_DBG_LABEL, $($args)*);
    };
}

#[macro_export]
macro_rules! dbg_encoder {
    ($($args:tt)*) => {
        #[cfg(debug_assertions)]
        $crate::log::debug!(target: $crate::ENCODER_DBG_LABEL, $($args)*);
    };
}

#[macro_export]
macro_rules! dbg_decoder {
    ($($args:tt)*) => {
        #[cfg(debug_assertions)]
        $crate::log::debug!(target: $crate::DECODER_DBG_LABEL, $($args)*);
    };
}

#[derive(SettingsSchema, Serialize, Deserialize, Clone)]
pub struct DebugGroupsConfig {
    #[schema(flag = "steamvr-restart")]
    pub server_impl: bool,
    #[schema(flag = "steamvr-restart")]
    pub client_impl: bool,
    #[schema(flag = "steamvr-restart")]
    pub server_core: bool,
    #[schema(flag = "steamvr-restart")]
    pub client_core: bool,
    #[schema(flag = "steamvr-restart")]
    pub connection: bool,
    #[schema(flag = "steamvr-restart")]
    pub sockets: bool,
    #[schema(flag = "steamvr-restart")]
    pub server_gfx: bool,
    #[schema(flag = "steamvr-restart")]
    pub client_gfx: bool,
    #[schema(flag = "steamvr-restart")]
    pub encoder: bool,
    #[schema(flag = "steamvr-restart")]
    pub decoder: bool,
}

pub fn filter_debug_groups(target: &str, config: &DebugGroupsConfig) -> bool {
    match target {
        SERVER_IMPL_DBG_LABEL => config.server_impl,
        CLIENT_IMPL_DBG_LABEL => config.client_impl,
        SERVER_CORE_DBG_LABEL => config.server_core,
        CLIENT_CORE_DBG_LABEL => config.client_core,
        CONNECTION_DBG_LABEL => config.connection,
        SOCKETS_DBG_LABEL => config.sockets,
        SERVER_GFX_DBG_LABEL => config.server_gfx,
        CLIENT_GFX_DBG_LABEL => config.client_gfx,
        ENCODER_DBG_LABEL => config.encoder,
        DECODER_DBG_LABEL => config.decoder,
        _ => true,
    }
}

pub fn is_enabled_debug_group(target: &str, config: &DebugGroupsConfig) -> bool {
    (config.server_impl && target == SERVER_IMPL_DBG_LABEL)
        || (config.client_impl && target == CLIENT_IMPL_DBG_LABEL)
        || (config.server_core && target == SERVER_CORE_DBG_LABEL)
        || (config.client_core && target == CLIENT_CORE_DBG_LABEL)
        || (config.connection && target == CONNECTION_DBG_LABEL)
        || (config.sockets && target == SOCKETS_DBG_LABEL)
        || (config.server_gfx && target == SERVER_GFX_DBG_LABEL)
        || (config.client_gfx && target == CLIENT_GFX_DBG_LABEL)
        || (config.encoder && target == ENCODER_DBG_LABEL)
        || (config.decoder && target == DECODER_DBG_LABEL)
}

#[derive(
    SettingsSchema, Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord,
)]
pub enum LogSeverity {
    Error = 3,
    Warning = 2,
    Info = 1,
    Debug = 0,
}

impl LogSeverity {
    pub fn from_log_level(level: log::Level) -> Self {
        match level {
            log::Level::Error => LogSeverity::Error,
            log::Level::Warn => LogSeverity::Warning,
            log::Level::Info => LogSeverity::Info,
            log::Level::Debug | log::Level::Trace => LogSeverity::Debug,
        }
    }

    pub fn into_log_level(self) -> log::Level {
        match self {
            LogSeverity::Error => log::Level::Error,
            LogSeverity::Warning => log::Level::Warn,
            LogSeverity::Info => log::Level::Info,
            LogSeverity::Debug => log::Level::Debug,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct LogEntry {
    pub severity: LogSeverity,
    pub content: String,
}

// AirFrameXR: no message boxes. ALVR showed a native dialog ("ALVR panicked", "ALVR warning", "ALVR error") from here; the streamer runs
// hidden behind its window, where a modal box nobody sees can only block. The text goes to the log, as it always did.
pub fn set_panic_hook() {
    std::panic::set_hook(Box::new(|panic_info| {
        let err_str = format!(
            "What happened:\n{panic_info}\n\nBacktrace:\n{:?}",
            Backtrace::new()
        );

        log::error!("ALVR panicked: {err_str}");
    }))
}

pub fn show_err<T, E: Display>(res: Result<T, E>) -> Option<T> {
    res.map_err(|e| log::error!("{e}")).ok()
}

pub trait ToAny<T> {
    fn to_any(self) -> Result<T>;
}

impl<T> ToAny<T> for Option<T> {
    fn to_any(self) -> Result<T> {
        match self {
            Some(value) => Ok(value),
            None => Err(anyhow::anyhow!("Unexpected None")),
        }
    }
}

impl<T, E: Error + Send + Sync + 'static> ToAny<T> for Result<T, E> {
    fn to_any(self) -> Result<T> {
        match self {
            Ok(value) => Ok(value),
            Err(e) => Err(e.into()),
        }
    }
}
