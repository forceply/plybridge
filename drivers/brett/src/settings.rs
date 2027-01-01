//! Adapter boundary: only a caller-supplied private cache path is allowed.
use std::path::PathBuf;
pub fn cache_dir() -> Option<PathBuf> {
    std::env::var_os("PLYBRIDGE_BRETT_CACHE").filter(|v| !v.is_empty()).map(PathBuf::from)
}
