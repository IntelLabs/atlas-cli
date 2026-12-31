use crate::error::Result;
use crate::manifest::ManifestFormat;
use serde::{Deserialize, Serialize};
use std::any::Any;

/// Represents metadata about a stored manifest
///
/// # Examples
///
/// ```
/// use atlas_cli::storage::traits::{ManifestMetadata, ManifestType};
///
/// let metadata = ManifestMetadata {
///     id: "model-123".to_string(),
///     name: "My Model".to_string(),
///     manifest_type: ManifestType::Model,
///     created_at: "2025-01-23T12:00:00Z".to_string(),
/// };
///
/// assert_eq!(metadata.id, "model-123");
/// assert_eq!(metadata.manifest_type, ManifestType::Model);
/// ```
#[derive(Clone, Serialize, Deserialize)]
pub struct ManifestMetadata {
    pub id: String,
    pub name: String,
    pub manifest_type: ManifestType,
    pub created_at: String,
}

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
pub enum ManifestType {
    Dataset,
    Model,
    Software,
    Unknown,
}

pub trait StorageBackend {
    fn get_base_uri(&self) -> String;
    fn store_manifest(&self, metadata: &ManifestFormat) -> Result<String>;
    fn retrieve_manifest(&self, id: &str) -> Result<ManifestFormat>;
    fn list_manifests(&self) -> Result<Vec<ManifestMetadata>>;
    fn delete_manifest(&self, id: &str) -> Result<()>;
    fn as_any(&self) -> &dyn Any;
}
