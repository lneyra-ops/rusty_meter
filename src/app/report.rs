//! Excel reports. Filled in by build 5.
use super::history::Mark;
use std::path::{Path, PathBuf};
pub fn export_history(folder: &Path, _marks: &[Mark], _ids: &[usize]) -> Result<PathBuf, String> {
    Ok(folder.to_path_buf())
}
