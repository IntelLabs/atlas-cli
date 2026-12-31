use crate::error::{Error, Result};
use crate::in_toto::dsse::Envelope;
use crate::storage::traits::StorageBackend;
use atlas_c2pa_lib::manifest::Manifest;
use serde::{Deserialize, Serialize};

pub use utils::{
    determine_manifest_type, extract_uuid_from_urn, manifest_type_to_str, manifest_type_to_string,
    parse_manifest_type,
};

pub mod config;
pub mod create;
pub mod evaluation;
pub mod link;
pub mod provenance_graph;
pub mod sign;
pub mod utils;
pub mod verify;

/// Asset type enum to distinguish between models, datasets, software, and evaluations
pub enum AssetKind {
    Model,
    Dataset,
    Software,
    Evaluation,
}

#[derive(Serialize, Deserialize)]
pub enum ManifestFormat {
    Standalone(Manifest),
    OMS(Envelope),
    // Future formats...
}

/// Lists manifests from storage, optionally filtered by asset type.
///
/// This function retrieves all manifests from the provided storage backend and optionally
/// filters them by asset kind (Model, Dataset, Software, or Evaluation). The filtered
/// manifests are then displayed with their metadata including ID, name, type, and creation time.
///
/// # Arguments
///
/// * `storage` - The storage backend to retrieve manifests from
/// * `asset_kind` - Optional filter for asset type; if None, all manifests are listed
///
/// # Returns
///
/// `Ok(())` on successful listing, or an error if storage retrieval fails.
///
/// # Examples
///
/// ```no_run
/// use atlas_cli::manifest::common::{AssetKind, list_manifests};
/// use atlas_cli::storage::traits::StorageBackend;
/// use atlas_cli::storage::filesystem::FilesystemStorage;
///
/// // Create or obtain a storage backend instance
/// let storage_backend: FilesystemStorage = FilesystemStorage::new("/path/to/storage").unwrap();
///
/// // List all manifests
/// list_manifests(&storage_backend, None).unwrap();
///
/// // List only model manifests
/// list_manifests(&storage_backend, Some(AssetKind::Model)).unwrap();
/// ```
pub fn list_manifests(storage: &dyn StorageBackend, asset_kind: Option<AssetKind>) -> Result<()> {
    let manifests = storage.list_manifests()?;

    // Filter manifests by type if asset_kind is specified
    let filtered_manifests = if let Some(kind) = asset_kind {
        manifests
            .into_iter()
            .filter(|m| match kind {
                AssetKind::Model => {
                    matches!(m.manifest_type, crate::storage::traits::ManifestType::Model)
                }
                AssetKind::Dataset => matches!(
                    m.manifest_type,
                    crate::storage::traits::ManifestType::Dataset
                ),
                AssetKind::Software => matches!(
                    m.manifest_type,
                    crate::storage::traits::ManifestType::Software
                ),
                AssetKind::Evaluation => {
                    // Check if manifest title or name contains "Evaluation"
                    m.name.contains("Evaluation") || m.name.contains("evaluation")
                }
            })
            .collect::<Vec<_>>()
    } else {
        manifests
    };

    // Display the manifests
    for metadata in filtered_manifests {
        println!(
            "Manifest: {} (ID: {}, Type: {:?}, Created: {})",
            metadata.name, metadata.id, metadata.manifest_type, metadata.created_at
        );
    }

    Ok(())
}

pub fn show_manifest(id: &str, storage: &(impl StorageBackend + ?Sized)) -> Result<()> {
    let manifest = storage.retrieve_manifest(id)?.get_standalone()?;

    println!("============ Manifest Details ============");
    println!("ID: {}", manifest.instance_id);
    println!("Title: {}", manifest.title);
    println!("Created: {}", manifest.created_at.0);
    println!("Claim Generator: {}", manifest.claim_generator);
    println!("Active: {}", manifest.is_active);

    // Display claim details
    println!("\n------------ Claim Details -------------");
    println!("Claim ID: {}", manifest.claim.instance_id);
    println!("Claim Generated: {}", manifest.claim.created_at.0);
    println!("Claim Generator: {}", manifest.claim.claim_generator_info);

    if let Some(signature) = &manifest.claim.signature {
        println!("\nSignature: {signature}");
    } else {
        println!("\nSignature: None (unsigned)");
    }

    // Display assertions
    println!("\n------------ Assertions -------------");
    for (i, assertion) in manifest.claim.created_assertions.iter().enumerate() {
        println!("\nAssertion #{}", i + 1);
        match assertion {
            atlas_c2pa_lib::assertion::Assertion::CreativeWork(creative) => {
                println!("  Type: CreativeWork");
                println!("  Context: {}", creative.context);
                println!("  Creative Type: {}", creative.creative_type);

                println!("  Authors:");
                for author in &creative.author {
                    println!("    - {} ({})", author.name, author.author_type);
                }
            }
            atlas_c2pa_lib::assertion::Assertion::Action(action) => {
                println!("  Type: Action");
                println!("  Actions:");
                for action in &action.actions {
                    println!("    - Action: {}", action.action);
                    if let Some(agent) = &action.software_agent {
                        println!("      Software Agent: {agent}");
                    }
                    if let Some(source_type) = &action.digital_source_type {
                        println!("      Digital Source Type: {source_type}");
                    }
                    if let Some(params) = &action.parameters {
                        println!(
                            "      Parameters: {}",
                            serde_json::to_string_pretty(params)
                                .unwrap_or_else(|_| format!("{params:?}"))
                        );
                    }
                }
            }
            _ => println!("  Unknown assertion type"),
        }
    }

    // Display ingredients
    println!("\n------------ Ingredients -------------");
    for (i, ingredient) in manifest.ingredients.iter().enumerate() {
        println!("\nIngredient #{}: {}", i + 1, ingredient.title);
        println!("  Document ID: {}", ingredient.document_id);
        println!("  Instance ID: {}", ingredient.instance_id);
        println!("  Format: {}", ingredient.format);
        println!("  Relationship: {}", ingredient.relationship);

        println!("  Data:");
        println!("    URL: {}", ingredient.data.url);
        println!("    Hash Algorithm: {}", ingredient.data.alg);
        println!("    Hash: {}", ingredient.data.hash);

        println!("    Data Types:");
        for data_type in &ingredient.data.data_types {
            println!("      - {data_type:?}");
        }

        if let Some(linked) = &ingredient.linked_ingredient {
            println!("  Linked Ingredient: {linked:?}");
        }

        if let Some(key) = &ingredient.public_key {
            println!("  Public Key: {key:?}");
        }
    }

    // Display cross-references if any
    if !manifest.cross_references.is_empty() {
        println!("\n------------ Cross References -------------");
        for (i, cross_ref) in manifest.cross_references.iter().enumerate() {
            println!("\nReference #{}", i + 1);
            println!("  URL: {}", cross_ref.manifest_url);
            println!("  Hash: {}", cross_ref.manifest_hash);
        }
    }

    Ok(())
}

impl ManifestFormat {
    pub fn is_standalone(&self) -> bool {
        match self {
            Self::Standalone(_) => true,
            _ => false,
        }
    }

    pub fn is_oms(&self) -> bool {
        match self {
            Self::OMS(_) => true,
            _ => false,
        }
    }

    pub fn get_standalone(&self) -> Result<Manifest> {
        if self.is_standalone() {
            if let Self::Standalone(manifest) = self {
                return Ok(manifest.clone());
            }
        }
        return Err(Error::Manifest(
            "Could not get Standalone manifest; format is either not Standalone or value is None "
                .to_string(),
        ));
    }

    pub fn get_oms_envelope(&self) -> Result<Envelope> {
        if self.is_oms() {
            if let Self::OMS(envelope) = self {
                return Ok(envelope.clone());
            }
        }
        return Err(Error::Manifest(
            "Could not get OMS envelope; format is either not OMS or value is None ".to_string(),
        ));
    }
}
