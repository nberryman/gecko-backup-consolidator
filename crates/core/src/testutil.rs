//! Test helpers (compiled only for tests).

use std::path::{Path, PathBuf};

/// A unique temporary directory removed on drop.
pub struct TempDir(PathBuf);

impl TempDir {
    pub fn new(tag: &str) -> Self {
        let p = std::env::temp_dir().join(format!("gecko-test-{tag}-{}", crate::util::new_id(tag)));
        std::fs::create_dir_all(&p).unwrap();
        Self(crate::util::normalize_path(&p))
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    pub fn write(&self, rel: &str, data: &[u8]) -> PathBuf {
        let p = crate::util::join_rel(&self.0, rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, data).unwrap();
        p
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        // Only ever removes the directory this helper created under the OS temp dir.
        if self.0.to_string_lossy().contains("gecko-test-") {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}
