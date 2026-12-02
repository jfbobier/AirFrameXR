use std::path::{Path, PathBuf};

// Layout of the installation. All paths are absolute
// AirFrameXR: only what the streamer reads is left (the session file, the session log, the connect / disconnect scripts); ALVR's
// dashboard, launcher, SteamVR driver, Vulkan layer and firewall script paths and the build-tree helpers are gone with their users.
#[derive(Clone, Default, Debug)]
pub struct Layout {
    // directory for storing configuration files (session.json)
    pub config_dir: PathBuf,
    // directory for storing log
    pub log_dir: PathBuf,
}

impl Layout {
    pub fn new(root: &Path) -> Self {
        Self {
            config_dir: root.to_owned(),
            log_dir: root.to_owned(),
        }
    }

    pub fn session(&self) -> PathBuf {
        self.config_dir.join("session.json")
    }

    pub fn session_log(&self) -> PathBuf {
        if cfg!(target_os = "linux") {
            self.log_dir.join("alvr_session_log.txt")
        } else {
            self.log_dir.join("session_log.txt")
        }
    }

    pub fn connect_script(&self) -> PathBuf {
        self.config_dir.join(if cfg!(windows) {
            "on_connect.bat"
        } else {
            "on_connect.sh"
        })
    }

    pub fn disconnect_script(&self) -> PathBuf {
        self.config_dir.join(if cfg!(windows) {
            "on_disconnect.bat"
        } else {
            "on_disconnect.sh"
        })
    }
}
