use crate::error::{Error, Result};
use crate::storage::traits::StorageBackend;
use crate::manifest::ManifestFormat;
use crate::manifest::verify::{validate_manifest_id, ensure_c2pa_urn, is_dataset_manifest};
use atlas_c2pa_lib::ingredient::{Ingredient, LinkedIngredient};
use atlas_c2pa_lib::manifest::Manifest;
use atlas_c2pa_lib::cross_reference::CrossReference;
use atlas_common::hash;
use atlas_common::hash::HashAlgorithm;

pub fn link_manifests(
    source_id: &str,
    target_id: &str,
    storage: &(impl StorageBackend + ?Sized),
) -> Result<()> {
    // Validate IDs format
    validate_manifest_id(source_id)?;
    validate_manifest_id(target_id)?;

    // Retrieve both manifests
    let mut source_manifest = match storage.retrieve_manifest(source_id) {
        Ok(metadata) => {
	    metadata.get_standalone()?
	},
        Err(e) => {
            return Err(Error::Manifest(format!(
                "Failed to retrieve source manifest {source_id}: {e}"
            )));
        }
    };

    let target_manifest = match storage.retrieve_manifest(target_id) {
        Ok(metadata) => {
	    metadata.get_standalone()?
	},
        Err(e) => {
            return Err(Error::Manifest(format!(
                "Failed to retrieve target manifest {target_id}: {e}"
            )));
        }
    };

    // Detect the hash algorithm used in the source manifest
    let algorithm = if let Some(first_ingredient) = source_manifest.ingredients.first() {
        hash::detect_hash_algorithm(first_ingredient.data.hash.as_str())
    } else {
        // If no ingredients, check if source manifest has any cross-references
        if let Some(first_cross_ref) = source_manifest.cross_references.first() {
            // Detect algorithm from existing cross-reference hash length
            hash::detect_hash_algorithm(&first_cross_ref.manifest_hash) // This already returns HashAlgorithm
        } else {
            hash::HashAlgorithm::Sha384 // Default if no ingredients or cross-references
        }
    };

    // Check if a cross-reference to this target already exists
    let duplicate_ref = source_manifest
        .cross_references
        .iter()
        .find(|cr| cr.manifest_url == target_id);

    if let Some(existing_ref) = duplicate_ref {
        println!("Warning: A cross-reference to {target_id} already exists");

        // Check if hash matches (if it doesn't, this could indicate a conflict)
        let target_json = serde_json::to_string(&target_manifest)
            .map_err(|e| Error::Serialization(e.to_string()))?;
        let target_hash = hash::calculate_hash_with_algorithm(target_json.as_bytes(), &algorithm);

        if existing_ref.manifest_hash != target_hash {
            // Handle conflict by creating a versioned reference
            println!("Manifest hash conflict detected, creating versioned reference");
            return create_versioned_link(
                source_manifest,
                target_manifest,
                source_id,
                target_id,
                storage,
                &algorithm,
            );
        } else {
            println!("Existing cross-reference is identical, no changes needed");
            return Ok(());
        }
    }

    // Create a hash of the target manifest using the detected algorithm
    let target_json =
        serde_json::to_string(&target_manifest).map_err(|e| Error::Serialization(e.to_string()))?;
    let target_hash = hash::calculate_hash_with_algorithm(target_json.as_bytes(), &algorithm);

    // Convert IDs to proper C2PA URNs if they're not already
    let target_urn = ensure_c2pa_urn(target_id);

    // Create a cross-reference from source to target
    let cross_reference = CrossReference::new(target_urn, target_hash);

    // Add the cross-reference to the source manifest
    source_manifest.cross_references.push(cross_reference);

    // Update the source manifest in storage
    let updated_id = storage.store_manifest(&ManifestFormat::Standalone(source_manifest.clone()))?;

    println!("Successfully linked manifest {source_id} to {target_id}");
    println!("Updated manifest ID: {updated_id}");
    println!("Using hash algorithm: {}", algorithm.as_str());

    Ok(())
}

// Create a versioned link when there's a conflict
fn create_versioned_link(
    mut source_manifest: atlas_c2pa_lib::manifest::Manifest,
    target_manifest: atlas_c2pa_lib::manifest::Manifest,
    source_id: &str,
    target_id: &str,
    storage: &(impl StorageBackend + ?Sized),
    algorithm: &HashAlgorithm,
) -> Result<()> {
    // Generate a versioned ID following C2PA spec section 8.2
    // Format: original_urn:claim_generator:version_reason
    // where version_reason is version_number_reason_code

    // Parse the existing ID to maintain the UUID part
    let parts: Vec<&str> = target_id.split(':').collect();
    let uuid_part = if parts.len() >= 3 {
        parts[2] // Extract UUID from urn:c2pa:UUID format
    } else {
        target_id // Use as-is if not in expected format
    };

    // Extract claim generator info
    let claim_generator = target_manifest.claim.claim_generator_info.clone();

    // Find next version number by looking at existing references
    let mut max_version = 0;
    for cr in &source_manifest.cross_references {
        if cr
            .manifest_url
            .starts_with(&format!("urn:c2pa:{uuid_part}:"))
        {
            let parts: Vec<&str> = cr.manifest_url.split(':').collect();
            if parts.len() >= 5 {
                if let Some(version_reason) = parts.get(4) {
                    if let Some(version_str) = version_reason.split('_').next() {
                        if let Ok(version) = version_str.parse::<i32>() {
                            max_version = max_version.max(version);
                        }
                    }
                }
            }
        }
    }

    // Create new versioned ID
    // Reason code 1 = Conflict with another C2PA Manifest
    let versioned_id = format!(
        "urn:c2pa:{}:{}:{}_{}",
        uuid_part,
        claim_generator,
        max_version + 1,
        1
    );

    // Create a hash of the target manifest using the specified algorithm
    let target_json =
        serde_json::to_string(&target_manifest).map_err(|e| Error::Serialization(e.to_string()))?;
    let target_hash = hash::calculate_hash_with_algorithm(target_json.as_bytes(), algorithm);

    // Create a cross-reference with the versioned ID
    let cross_reference = CrossReference::new(versioned_id.clone(), target_hash);

    // Add the cross-reference to the source manifest
    source_manifest.cross_references.push(cross_reference);

    // Update the source manifest in storage
    let updated_id = storage.store_manifest(&ManifestFormat::Standalone(source_manifest.clone()))?;

    println!(
        "Successfully linked manifest {source_id} to {target_id} (versioned as {versioned_id})"
    );
    println!("Updated manifest ID: {updated_id}");
    println!("Using hash algorithm: {}", algorithm.as_str());

    Ok(())
}

/// Links a dataset ingredient to a model ingredient
pub fn link_dataset_to_model(
    model_manifest_id: &str,
    dataset_manifest_id: &str,
    storage: &dyn StorageBackend,
) -> Result<Manifest> {
    // Retrieve both manifests
    let mut model_manifest = storage.retrieve_manifest(model_manifest_id)?.get_standalone()?;
    let dataset_manifest = storage.retrieve_manifest(dataset_manifest_id)?.get_standalone()?;
    
    // Verify the dataset manifest type
    if !is_dataset_manifest(&dataset_manifest) {
        return Err(Error::Validation(format!(
            "Manifest {dataset_manifest_id} is not a dataset manifest"
        )));
    }
    
    // Get all dataset ingredients
    let dataset_ingredients = dataset_manifest.ingredients;
    
    // Update each model ingredient with dataset links
    for model_ingredient in &mut model_manifest.ingredients {
        for dataset_ingredient in &dataset_ingredients {
            // Create linked ingredient
            let linked_ingredient = create_linked_ingredient(dataset_ingredient)?;
            model_ingredient.data.linked_ingredient_url =
                Some(dataset_ingredient.data.url.clone());
            model_ingredient.data.linked_ingredient_hash =
                Some(dataset_ingredient.data.hash.clone());
            model_ingredient.linked_ingredient = Some(linked_ingredient);
        }
    }
    
    // Store updated model manifest
    storage.store_manifest(&ManifestFormat::Standalone(model_manifest.clone()))?;
    
    Ok(model_manifest)
}

/// Creates linked ingredient from a dataset ingredient
fn create_linked_ingredient(dataset_ingredient: &Ingredient) -> Result<LinkedIngredient> {
    Ok(LinkedIngredient {
        url: dataset_ingredient.data.url.clone(),
        hash: dataset_ingredient.data.hash.clone(),
        media_type: dataset_ingredient.format.clone(),
    })
}
