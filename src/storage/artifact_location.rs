use crate::error::Error;
use crate::error::Result;
use crate::storage::ManifestType;
use atlas_common::hash;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::path::PathBuf;

/// Represents the location and verification info for an artifact
///
/// # Examples
///
/// ```no_run
/// use atlas_cli::storage::artifact_location::ArtifactLocation;
/// use std::path::PathBuf;
///
/// // Create from a file path
/// let path = PathBuf::from("model.onnx");
/// let location = ArtifactLocation::new(path).unwrap();
///
/// // Verify the file hasn't changed
/// assert!(location.verify().unwrap());
/// ```
///
/// ```
/// use atlas_cli::storage::artifact_location::ArtifactLocation;
/// use std::path::PathBuf;
///
/// // Create manually
/// let location = ArtifactLocation {
///     url: "file:///path/to/file".to_string(),
///     file_path: Some(PathBuf::from("/path/to/file")),
///     hash: "a".repeat(64),
/// };
///
/// assert!(location.file_path.is_some());
/// ```
#[derive(Clone, Serialize, Deserialize)]
pub struct ArtifactLocation {
    pub url: String,
    pub file_path: Option<PathBuf>,
    pub hash: String,
}

impl fmt::Display for ManifestType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ManifestType::Dataset => write!(f, "Dataset"),
            ManifestType::Model => write!(f, "Model"),
            ManifestType::Software => write!(f, "Software"),
            ManifestType::Unknown => write!(f, "Unknown"),
        }
    }
}

impl ArtifactLocation {
    pub fn new(path: PathBuf) -> Result<Self> {
        let hash = hash::calculate_file_hash(&path)
            .map_err(|e| Error::Hash(format!("Failed to compute hash for file: {e}")))?;
        let url = format!("file://{}", path.to_string_lossy());

        Ok(Self {
            url,
            file_path: Some(path),
            hash,
        })
    }

    pub fn verify(&self) -> Result<bool> {
        match &self.file_path {
            Some(path) => {
                // Hash with the algorithm implied by the recorded digest rather than
                // assuming the default, so SHA-256 and SHA-512 artifacts verify too.
                let algorithm = hash::detect_hash_algorithm(&self.hash);
                let current_hash = hash::calculate_file_hash_with_algorithm(path, &algorithm)
                    .map_err(|e| Error::Hash(format!("Failed to compute hash for file: {e}")))?;
                Ok(current_hash == self.hash)
            }
            None => Err(Error::Validation(
                "No file path available for verification".to_string(),
            )),
        }
    }
}
