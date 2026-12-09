//! AirFrameXR's version and its portable install layout. (The name is from before the rename: the project was VisionALVR. The build scripts
//! read VERSION from this file.)
use std::path::{Path, PathBuf};

pub const VERSION: &str = "2.0.1";

/// Portable install: everything sits in the folder the user unzipped (`alvr_host.exe` next to the runtime DLLs), with
/// `config/` (session.json, airframexr.json) and `logs/` inside it.
pub struct Install {
    pub dir: PathBuf,
    pub config: PathBuf,
    pub logs: PathBuf,
}

impl Install {
    pub fn new(dir: &Path) -> Self {
        Self { dir: dir.to_path_buf(), config: dir.join("config"), logs: dir.join("logs") }
    }
}
