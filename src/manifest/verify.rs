use crate::error::{Error, Result};
use crate::storage::traits::StorageBackend;
use atlas_c2pa_lib::assertion::Assertion;
use atlas_c2pa_lib::asset_type::AssetType;
use atlas_c2pa_lib::manifest::Manifest;
use atlas_common::hash;
use std::path::PathBuf;
use uuid::Uuid;

/// Performs comprehensive verification of a manifest.
///
/// This function verifies a manifest by performing multiple validation steps:
/// 1. Validates the manifest structure against C2PA specifications
/// 2. Verifies hash integrity of all ingredients (file-based and URL-based)
/// 3. Validates cross-references to linked manifests
/// 4. Checks asset-specific requirements based on manifest type
///
/// The verification process ensures that the manifest is structurally valid and that
/// all referenced artifacts maintain their integrity since the manifest was created.
///
/// # Arguments
///
/// * `id` - The unique identifier of the manifest to verify
/// * `storage` - The storage backend to retrieve the manifest and linked manifests
///
/// # Returns
///
/// `Ok(())` if verification succeeds, or an error describing the verification failure.
///
/// # Errors
///
/// Returns an error if:
/// - Manifest cannot be retrieved from storage
/// - Manifest structure is invalid
/// - Any ingredient hash verification fails
/// - Cross-reference verification fails
/// - Asset-specific requirements are not met
///
/// # Examples
///
/// ```no_run
/// use atlas_cli::manifest::verify::verify_manifest;
/// use atlas_cli::storage::traits::StorageBackend;
/// use atlas_cli::storage::filesystem::FilesystemStorage;
///
/// // Create or obtain a storage backend instance
/// let storage_backend: FilesystemStorage = FilesystemStorage::new("/path/to/storage").unwrap();
///
/// let manifest_id = "manifest-123";
/// verify_manifest(manifest_id, &storage_backend).unwrap();
/// println!("✓ Manifest verification successful");
/// ```
pub fn verify_manifest(id: &str, storage: &dyn StorageBackend) -> Result<()> {
    let manifest = storage.retrieve_manifest(id)?.get_standalone()?;

    // Step 1: Verify the manifest structure
    atlas_c2pa_lib::manifest::validate_manifest(&manifest)
        .map_err(|e| crate::error::Error::Validation(e.to_string()))?;

    println!("Verifying manifest with ID: {id}");

    // Step 2: Verify each ingredient's hash
    for ingredient in &manifest.ingredients {
        println!("Verifying ingredient: {}", ingredient.title);

        // Resolve the ingredient URL to a local path. An ingredient whose content
        // cannot be read cannot be verified, so anything unresolvable is rejected
        // rather than skipped.
        let path = resolve_verifiable_path(&ingredient.data.url).map_err(|reason| {
            Error::Validation(format!(
                "Cannot verify component {}: {reason}",
                ingredient.title
            ))
        })?;

        // Use the algorithm implied by the recorded digest, matching how
        // cross-references below are verified.
        let algorithm = hash::detect_hash_algorithm(&ingredient.data.hash);
        let calculated_hash =
            hash::calculate_file_hash_with_algorithm(&path, &algorithm).map_err(|e| {
                Error::Validation(format!(
                    "Error verifying component {}: {}. The file may be missing or inaccessible.",
                    ingredient.title, e
                ))
            })?;

        if calculated_hash != ingredient.data.hash {
            return Err(Error::Validation(format!(
                "Hash verification failed for component: {}. The file may have been modified.",
                ingredient.title
            )));
        }

        println!(
            "✓ Successfully verified hash for component: {}",
            ingredient.title
        );
    }

    // Step 3: Verify cross-references if present
    if !manifest.cross_references.is_empty() {
        println!("Verifying cross-references...");

        for cross_ref in &manifest.cross_references {
            let linked_manifest: Manifest = storage
                .retrieve_manifest(&cross_ref.manifest_url)?
                .get_standalone()?;
            let manifest_json = serde_json::to_string(&linked_manifest)
                .map_err(|e| Error::Serialization(e.to_string()))?;
            let algorithm = hash::detect_hash_algorithm(&cross_ref.manifest_hash);
            let calculated_hash =
                hash::calculate_hash_with_algorithm(manifest_json.as_bytes(), &algorithm);

            if calculated_hash != cross_ref.manifest_hash {
                return Err(Error::Validation(format!(
                    "Cross-reference verification failed for linked manifest: {}. Hash mismatch: stored={}, calculated={}",
                    cross_ref.manifest_url, cross_ref.manifest_hash, calculated_hash
                )));
            }
            println!(
                "✓ Verified cross-reference to manifest: {}",
                cross_ref.manifest_url
            );
        }
    }

    // Step 4: Verify asset-specific requirements
    verify_asset_specific_requirements(&manifest)?;

    println!("✓ Manifest verification successful");
    Ok(())
}

pub fn validate_linked_manifests(
    manifest_id: &str,
    storage: &(impl StorageBackend + ?Sized),
) -> Result<()> {
    let manifest = storage.retrieve_manifest(manifest_id)?.get_standalone()?;

    println!("Validating cross-references for manifest: {manifest_id}");

    if manifest.cross_references.is_empty() {
        println!("No cross-references found in manifest");
        return Ok(());
    }

    println!("Found {} cross-references", manifest.cross_references.len());

    let mut validation_errors = Vec::new();

    for (index, cross_ref) in manifest.cross_references.iter().enumerate() {
        println!(
            "\nValidating cross-reference #{}: {}",
            index + 1,
            cross_ref.manifest_url
        );

        // Validate the hash format first
        if let Err(hash_err) = hash::validate_hash_format(&cross_ref.manifest_hash) {
            let error = format!("Invalid hash format: {hash_err}");
            validation_errors.push(error.clone());
            println!("  ❌ {error}");
            continue;
        }

        // Try to retrieve the referenced manifest
        match storage.retrieve_manifest(&cross_ref.manifest_url) {
            Ok(metadata) => {
                let referenced_manifest = metadata.get_standalone()?;

                // Calculate hash of the referenced manifest
                let ref_json = match serde_json::to_string(&referenced_manifest) {
                    Ok(json) => json,
                    Err(e) => {
                        let error = format!("Failed to serialize referenced manifest: {e}");
                        validation_errors.push(error.clone());
                        println!("  ❌ {error}");
                        continue;
                    }
                };

                let algorithm = hash::detect_hash_algorithm(&cross_ref.manifest_hash);

                let calculated_hash =
                    hash::calculate_hash_with_algorithm(ref_json.as_bytes(), &algorithm);

                // Compare calculated hash with stored hash
                if calculated_hash == cross_ref.manifest_hash {
                    println!("  ✓ Hash verification successful");
                } else {
                    let error = format!(
                        "Hash mismatch for manifest {}: stored={}, calculated={}",
                        cross_ref.manifest_url, cross_ref.manifest_hash, calculated_hash
                    );
                    validation_errors.push(error.clone());
                    println!("  ❌ {error}");
                }

                // Check manifest structure
                match atlas_c2pa_lib::manifest::validate_manifest(&referenced_manifest) {
                    Ok(_) => println!("  ✓ Manifest structure validation successful"),
                    Err(e) => {
                        let error = format!("Manifest structure validation failed: {e}");
                        validation_errors.push(error.clone());
                        println!("  ❌ {error}");
                    }
                }
            }
            Err(e) => {
                let error = format!("Failed to retrieve referenced manifest: {e}");
                validation_errors.push(error.clone());
                println!("  ❌ {error}");
            }
        }
    }

    // Summarize validation results
    if validation_errors.is_empty() {
        println!("\nAll cross-references validated successfully");
        Ok(())
    } else {
        println!(
            "\nValidation failed with {} errors:",
            validation_errors.len()
        );
        for (i, error) in validation_errors.iter().enumerate() {
            println!("  {}. {}", i + 1, error);
        }
        Err(Error::Validation(
            "Cross-reference validation failed".to_string(),
        ))
    }
}

/// Helper function to verify a single manifest link
pub fn verify_manifest_link(
    source_id: &str,
    target_id: &str,
    storage: &(impl StorageBackend + ?Sized),
) -> Result<bool> {
    let source_manifest = storage.retrieve_manifest(source_id)?.get_standalone()?;

    // Find the cross-reference to the target
    let target_urn = ensure_c2pa_urn(target_id);
    let cross_ref = source_manifest
        .cross_references
        .iter()
        .find(|cr| cr.manifest_url == target_id || cr.manifest_url == target_urn);

    match cross_ref {
        Some(reference) => {
            // Target reference found, verify hash
            let target_manifest = storage.retrieve_manifest(target_id)?;
            let target_json = serde_json::to_string(&target_manifest)
                .map_err(|e| Error::Serialization(e.to_string()))?;
            let algorithm = hash::detect_hash_algorithm(&reference.manifest_hash);
            let calculated_hash =
                hash::calculate_hash_with_algorithm(target_json.as_bytes(), &algorithm);

            if calculated_hash == reference.manifest_hash {
                println!("Manifest link verified: {source_id} -> {target_id}");
                println!("Hash verification successful");
                Ok(true)
            } else {
                println!("Hash mismatch for linked manifest: {target_id}");
                println!("  Stored hash:     {}", reference.manifest_hash);
                println!("  Calculated hash: {calculated_hash}");
                Ok(false)
            }
        }
        None => {
            println!("No link found from {source_id} to {target_id}");
            Ok(false)
        }
    }
}

/// Validate a manifest ID format
///
/// # Examples
///
/// ```
/// use atlas_cli::manifest::verify::validate_manifest_id;
/// use uuid::Uuid;
///
/// // Valid UUID
/// let uuid = Uuid::new_v4().to_string();
/// assert!(validate_manifest_id(&uuid).is_ok());
///
/// // Valid C2PA URN
/// let urn = format!("urn:c2pa:{}", uuid);
/// assert!(validate_manifest_id(&urn).is_ok());
///
/// // Invalid: empty string
/// assert!(validate_manifest_id("").is_err());
///
/// // Valid: alphanumeric ID
/// assert!(validate_manifest_id("model-123").is_ok());
/// ```
pub fn validate_manifest_id(id: &str) -> Result<()> {
    // Basic validation
    if id.is_empty() {
        return Err(Error::Validation("Manifest ID cannot be empty".to_string()));
    }

    // Check if it's already a C2PA URN
    if id.starts_with("urn:c2pa:") {
        // Full validation according to spec
        let parts: Vec<&str> = id.split(':').collect();

        // Minimum: urn:c2pa:UUID
        if parts.len() < 3 {
            return Err(Error::Validation(
                "Invalid C2PA URN format. Expected urn:c2pa:UUID[:claim_generator[:version_reason]]".to_string()
            ));
        }

        // Validate UUID part
        if Uuid::parse_str(parts[2]).is_err() {
            return Err(Error::Validation(format!(
                "Invalid UUID in C2PA URN: '{}'",
                parts[2]
            )));
        }

        // If version_reason is present, validate it (format: version_reason)
        if parts.len() >= 5 {
            let version_reason = parts[4];
            let vr_parts: Vec<&str> = version_reason.split('_').collect();

            if vr_parts.len() != 2 {
                return Err(Error::Validation(format!(
                    "Invalid version_reason format: expected 'version_reason', got '{version_reason}'"
                )));
            }

            // Validate that both parts are numeric
            if vr_parts[0].parse::<u32>().is_err() {
                return Err(Error::Validation(format!(
                    "Invalid version number in version_reason: '{}'",
                    vr_parts[0]
                )));
            }

            if vr_parts[1].parse::<u32>().is_err() {
                return Err(Error::Validation(format!(
                    "Invalid reason code in version_reason: '{}'",
                    vr_parts[1]
                )));
            }
        }
    } else {
        // If not a URN, try to validate as UUID or other format
        if Uuid::parse_str(id).is_ok() {
            // Valid UUID, which is good
        } else if !id
            .chars()
            .all(|c| c.is_alphanumeric() || c == '-' || c == '_')
        {
            // Basic validation for other ID formats
            return Err(Error::Validation(format!(
                "Invalid manifest ID format: '{id}'. Expected URN, UUID, or alphanumeric ID"
            )));
        }
    }

    Ok(())
}

/// Ensure an ID is in C2PA URN format
///
/// # Examples
///
/// ```
/// use atlas_cli::manifest::verify::ensure_c2pa_urn;
/// use uuid::Uuid;
///
/// // UUID gets converted to URN
/// let uuid = Uuid::new_v4().to_string();
/// let urn = ensure_c2pa_urn(&uuid);
/// assert!(urn.starts_with("urn:c2pa:"));
///
/// // Already a URN remains unchanged
/// let existing_urn = "urn:c2pa:12345678-1234-1234-1234-123456789012";
/// assert_eq!(ensure_c2pa_urn(existing_urn), existing_urn);
///
/// // Non-UUID gets new UUID generated
/// let result = ensure_c2pa_urn("custom-id");
/// assert!(result.starts_with("urn:c2pa:"));
/// ```
pub fn ensure_c2pa_urn(id: &str) -> String {
    if id.starts_with("urn:c2pa:") {
        id.to_string() // Already in correct format
    } else if Uuid::parse_str(id).is_ok() {
        // It's a valid UUID, convert to URN
        format!("urn:c2pa:{id}")
    } else {
        // Not a UUID, generate a new one
        let uuid = Uuid::new_v4(); // Using new_v4() instead of new_v5()
        format!("urn:c2pa:{uuid}")
    }
}

/// Returns true if `url` starts with a URL scheme (`scheme:`).
///
/// A scheme must be at least two characters long so that a Windows drive letter
/// such as `C:\models\m.onnx` is treated as a path rather than a scheme.
fn has_url_scheme(url: &str) -> bool {
    let Some(separator) = url.find(':') else {
        return false;
    };
    let scheme = &url[..separator];

    scheme.len() >= 2
        && scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

/// Resolve an ingredient URL to a local path whose contents can be hashed.
///
/// Accepts `file://` URLs and bare local paths. Any other scheme (`https://`,
/// `s3://`, a URN, ...) refers to content this tool cannot read, so it cannot be
/// verified and is rejected: verification must never report success for an
/// ingredient whose hash was not actually checked.
///
/// On failure returns the reason, for the caller to attribute to an ingredient.
fn resolve_verifiable_path(url: &str) -> std::result::Result<PathBuf, String> {
    if let Some(path) = url.strip_prefix("file://") {
        return Ok(PathBuf::from(path));
    }

    if has_url_scheme(url) {
        return Err(format!(
            "unsupported URL scheme in '{url}'. Only file:// URLs and local paths can be verified"
        ));
    }

    Ok(PathBuf::from(url))
}

// Verify asset-specific requirements based on the manifest content
fn verify_asset_specific_requirements(manifest: &Manifest) -> Result<()> {
    // Determines the asset type from the manifest contents
    let is_dataset = is_dataset_manifest(manifest);
    let is_model = is_model_manifest(manifest);
    let is_software = is_software_manifest(manifest);
    let is_evaluation = is_evaluation_manifest(manifest);

    // Verify that at least one ingredient exists (except for evaluations)
    if !is_evaluation && manifest.ingredients.is_empty() {
        return Err(Error::Validation(
            "Manifest must contain at least one ingredient".to_string(),
        ));
    }

    // Check for dataset, model, software, or evaluation assertion
    if let Some(claim) = &manifest.claim_v2 {
        if is_dataset {
            let has_dataset_assertion = claim.created_assertions.iter().any(|assertion| {
                matches!(assertion, Assertion::CreativeWork(creative_work) if creative_work.creative_type == "Dataset")
            });

            let has_dataset_assertion_in_claim = if !has_dataset_assertion {
                manifest.claim.created_assertions.iter().any(|assertion| {
                    matches!(assertion, Assertion::CreativeWork(creative_work) if creative_work.creative_type == "Dataset")
                })
            } else {
                false
            };

            if !has_dataset_assertion && !has_dataset_assertion_in_claim {
                println!(
                    "WARNING: Dataset manifest doesn't contain a Dataset creative work assertion"
                );

                return Err(Error::Validation(
                    "Dataset manifest must contain a Dataset creative work assertion".to_string(),
                ));
            }
        }

        if is_model {
            let has_model_assertion = claim.created_assertions.iter().any(|assertion| {
                matches!(assertion, Assertion::CreativeWork(creative_work) if creative_work.creative_type == "Model")
            });

            let has_model_assertion_in_claim = if !has_model_assertion {
                manifest.claim.created_assertions.iter().any(|assertion| {
                    matches!(assertion, Assertion::CreativeWork(creative_work) if creative_work.creative_type == "Model")
                })
            } else {
                false
            };

            if !has_model_assertion && !has_model_assertion_in_claim {
                println!("WARNING: Model manifest doesn't contain a Model creative work assertion");

                return Err(Error::Validation(
                    "Model manifest must contain a Model creative work assertion".to_string(),
                ));
            }
        }

        if is_software {
            let has_software_assertion = claim.created_assertions.iter().any(|assertion| {
                matches!(assertion, Assertion::CreativeWork(creative_work) if creative_work.creative_type == "Software")
            });

            let has_software_parameters = claim.created_assertions.iter().any(|assertion| {
                if let Assertion::Action(action_assertion) = assertion {
                    action_assertion.actions.iter().any(|action| {
                        if let Some(params) = &action.parameters {
                            params.get("software_type").is_some()
                        } else {
                            false
                        }
                    })
                } else {
                    false
                }
            });

            if !has_software_assertion && !has_software_parameters {
                println!(
                    "WARNING: Software manifest doesn't contain a Software creative work assertion or software_type parameter"
                );

                return Err(Error::Validation(
                    "Software manifest must contain a Software creative work assertion or software_type parameter".to_string(),
                ));
            }
        }

        if is_evaluation {
            let has_evaluation_assertion = claim.created_assertions.iter().any(|assertion| {
                matches!(assertion, Assertion::CreativeWork(creative_work) if creative_work.creative_type == "EvaluationResult")
            });

            if !has_evaluation_assertion {
                println!(
                    "WARNING: Evaluation manifest doesn't contain an EvaluationResult creative work assertion"
                );

                return Err(Error::Validation(
                    "Evaluation manifest must contain an EvaluationResult creative work assertion"
                        .to_string(),
                ));
            }
        }
    }

    Ok(())
}

// Helper function to determine if a manifest is for a dataset
pub fn is_dataset_manifest(manifest: &Manifest) -> bool {
    // Check if it's an evaluation manifest - if so, it's NOT a dataset
    if is_evaluation_manifest(manifest) {
        return false;
    }

    // Now proceed with the regular dataset checking
    let has_dataset_ingredients = manifest.ingredients.iter().any(|ingredient| {
        ingredient.data.data_types.iter().any(|t| {
            matches!(
                t,
                AssetType::Dataset
                    | AssetType::DatasetOnnx
                    | AssetType::DatasetTensorFlow
                    | AssetType::DatasetPytorch
            )
        })
    });

    let has_dataset_assertion = if let Some(claim) = &manifest.claim_v2 {
        claim.created_assertions.iter().any(|assertion| {
            matches!(assertion, Assertion::CreativeWork(creative_work) if creative_work.creative_type == "Dataset")
        })
    } else {
        false
    };

    has_dataset_ingredients || has_dataset_assertion
}

// Helper function to determine if a manifest is for a model
fn is_model_manifest(manifest: &Manifest) -> bool {
    // Check if any ingredients have model type
    let has_model_ingredients = manifest.ingredients.iter().any(|ingredient| {
        ingredient.data.data_types.iter().any(|t| {
            matches!(
                t,
                AssetType::Model
                    | AssetType::ModelOnnx
                    | AssetType::ModelTensorFlow
                    | AssetType::ModelPytorch
                    | AssetType::ModelOpenVino
            )
        })
    });

    // Check for model assertion
    let has_model_assertion = if let Some(claim) = &manifest.claim_v2 {
        claim.created_assertions.iter().any(|assertion| {
            matches!(assertion, Assertion::CreativeWork(creative_work) if creative_work.creative_type == "Model")
        })
    } else if let Some(Assertion::CreativeWork(creative_work)) = manifest
        .claim
        .created_assertions
        .iter()
        .find(|a| matches!(a, Assertion::CreativeWork(_)))
    {
        // Check in the old claim field as a fallback
        creative_work.creative_type == "Model"
    } else {
        false
    };

    // Returns true if either condition is met
    has_model_ingredients || has_model_assertion
}

// Helper function to check if a manifest is a software manifest
fn is_software_manifest(manifest: &Manifest) -> bool {
    // Check if any ingredients have software type
    let has_software_ingredients = manifest.ingredients.iter().any(|ingredient| {
        ingredient
            .data
            .data_types
            .iter()
            .any(|t| matches!(t, AssetType::Generator))
    });

    // Check for software assertion
    let has_software_assertion = if let Some(claim) = &manifest.claim_v2 {
        claim.created_assertions.iter().any(|assertion| {
            matches!(assertion, Assertion::CreativeWork(creative_work) if creative_work.creative_type == "Software")
        })
    } else {
        false
    };

    // Check for software parameters in actions
    let has_software_parameters = if let Some(claim) = &manifest.claim_v2 {
        claim.created_assertions.iter().any(|assertion| {
            if let Assertion::Action(action_assertion) = assertion {
                action_assertion.actions.iter().any(|action| {
                    if let Some(params) = &action.parameters {
                        params.get("software_type").is_some()
                    } else {
                        false
                    }
                })
            } else {
                false
            }
        })
    } else {
        false
    };

    has_software_ingredients || has_software_assertion || has_software_parameters
}

// Helper function to check if a manifest is an evaluation manifest
fn is_evaluation_manifest(manifest: &Manifest) -> bool {
    if let Some(claim) = &manifest.claim_v2 {
        claim.created_assertions.iter().any(|assertion| {
            matches!(assertion, Assertion::CreativeWork(creative_work) if creative_work.creative_type == "EvaluationResult")
        })
    } else {
        false
    }
}
