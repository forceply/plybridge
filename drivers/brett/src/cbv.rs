//! Adapter boundary: archive extraction intentionally excluded from this helper.
use std::path::{Path, PathBuf};
pub fn materialize_with_progress(_archive: &Path, _progress: impl FnMut(&str)) -> anyhow::Result<PathBuf> {
    anyhow::bail!("Brett isolated driver: CBV archives are not admitted")
}
