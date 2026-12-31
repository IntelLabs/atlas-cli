use crate::cc_attestation;
use crate::error::{Error, Result};
use crate::in_toto;
use crate::manifest::config::ManifestCreationConfig;
use crate::manifest::utils::{
    determine_dataset_type, determine_format, determine_model_type, determine_software_type,
};
use crate::manifest::{AssetKind, ManifestFormat};
use crate::signing::signable::Signable;
use atlas_c2pa_lib::assertion::{
    Action, ActionAssertion, Assertion, Author, CreativeWorkAssertion, CustomAssertion,
};
use atlas_c2pa_lib::asset_type::AssetType;
use atlas_c2pa_lib::claim::ClaimV2;
use atlas_c2pa_lib::cross_reference::CrossReference;
use atlas_c2pa_lib::datetime_wrapper::OffsetDateTimeWrapper;
use atlas_c2pa_lib::ingredient::{Ingredient, IngredientData};
use atlas_c2pa_lib::manifest::Manifest;
use atlas_common::HashAlgorithm;
use atlas_common::hash;
use serde_json::{to_string, to_string_pretty};
use std::path::Path;
use tdx_workload_attestation::get_platform_name;
use time::OffsetDateTime;
use uuid::Uuid;

const CLAIM_GENERATOR: &str = "atlas-cli:0.3.0";

pub fn create_model_manifest(config: ManifestCreationConfig) -> Result<()> {
    create_manifest(config, AssetKind::Model)
}

pub fn create_dataset_manifest(config: ManifestCreationConfig) -> Result<()> {
    create_manifest(config, AssetKind::Dataset)
}

pub fn create_software_manifest(
    mut config: ManifestCreationConfig,
    software_type: String,
    version: Option<String>,
) -> Result<()> {
    config.software_type = Some(software_type.clone());
    config.version = version.clone();

    // Combine software_type and version into description or metadata
    let enhanced_description = match (&config.description, &version) {
        (Some(desc), Some(ver)) => Some(format!("{desc} (Type: {software_type}, Version: {ver})")),
        (Some(desc), None) => Some(format!("{desc} (Type: {software_type})")),
        (None, Some(ver)) => Some(format!("Type: {software_type}, Version: {ver}")),
        (None, None) => Some(format!("Type: {software_type}")),
    };

    // Update the description in the config
    config.description = enhanced_description;

    // Call the common implementation with AssetKind::Software
    create_manifest(config, AssetKind::Software)
}

/// Creates a manifest for a model, dataset, software, or evaluation
pub fn create_manifest(config: ManifestCreationConfig, asset_kind: AssetKind) -> Result<()> {
    create_and_store_manifest(&config, asset_kind, "standalone")
}

/// Creates an OpenSSF Model Signing (OMS) compliant C2PA manifest for a model.
///
/// This function generates a manifest that conforms to the OpenSSF Model Signing specification,
/// creating an in-toto format Statement with a DSSE (Dead Simple Signing Envelope). The manifest
/// is specifically designed for model artifacts and includes proper subject hash calculation
/// according to OMS requirements.
///
/// # Arguments
///
/// * `config` - The manifest creation configuration, must include a signing key for OMS format
///
/// # Returns
///
/// `Ok(())` on successful manifest creation, or an error if creation fails.
///
/// # Errors
///
/// Returns an error if:
/// - No signing key is provided (OMS format requires signing)
/// - Subject hash calculation fails
/// - Manifest serialization fails
/// - Storage operations fail
///
/// # Examples
///
/// ```no_run
/// use atlas_cli::manifest::config::ManifestCreationConfig;
/// use atlas_cli::manifest::common::create_oms_manifest;
/// use atlas_common::HashAlgorithm;
/// use std::path::PathBuf;
///
/// let config = ManifestCreationConfig {
///     name: "test-model".to_string(),
///     description: Some("A test model".to_string()),
///     author_name: Some("Test Author".to_string()),
///     author_org: Some("Test Org".to_string()),
///     paths: vec![PathBuf::from("model.onnx")],
///     ingredient_names: vec!["model".to_string()],
///     hash_alg: HashAlgorithm::Sha384,
///     key_path: Some(PathBuf::from("private_key.pem")),
///     output_encoding: "json".to_string(),
///     print: true,
///     storage: None,
///     with_cc: false,
///     linked_manifests: None,
///     custom_fields: None,
///     software_type: None,
///     version: None,
/// };
///
/// create_oms_manifest(config).unwrap();
/// ```
pub fn create_oms_manifest(config: ManifestCreationConfig) -> Result<()> {
    create_and_store_manifest(&config, AssetKind::Model, "oms")
}

pub fn create_and_store_manifest(
    config: &ManifestCreationConfig,
    asset_kind: AssetKind,
    format: &str,
) -> Result<()> {
    let signed_manifest = match format.to_lowercase().as_str() {
        "standalone" => {
            let mut manifest = create_c2pa_manifest(&config, asset_kind)?;
            if let Some(key_file) = &config.key_path {
                manifest.sign(key_file.to_path_buf(), config.hash_alg.clone())?;
            }

            ManifestFormat::Standalone(manifest.clone())
        }
        "oms" => {
            let manifest = create_c2pa_manifest(&config, AssetKind::Model)?;

            // Generate the in-toto format Statement and sign the DSSE

            // we need to convert this into a string to serialize into the Struct proto expected by in-toto
            let manifest_json =
                to_string(&manifest).map_err(|e| Error::Serialization(e.to_string()))?;
            let manifest_proto = in_toto::json_to_struct_proto(&manifest_json)?;

            let subject_hash = generate_oms_subject_hash(&manifest, &config.hash_alg)?;

            let subject = in_toto::make_minimal_resource_descriptor(
                &config.name,
                &config.hash_alg.as_str(),
                &subject_hash,
            );
            let key_path = config.key_path.as_ref().ok_or_else(|| {
                Error::Validation("OMS format requires a signing key".to_string())
            })?;

            let envelope = in_toto::generate_signed_statement_v1(
                &[subject],
                "https://spec.c2pa.org/specifications/specifications/2.2",
                &manifest_proto,
                key_path.to_path_buf(),
                config.hash_alg.clone(),
            )?;

            ManifestFormat::OMS(envelope)
        }
        _ => {
            return Err(Error::InitializationError(
                "Unsupported manifest format".to_string(),
            ));
        }
    };

    // Output metadata if requested
    if config.print || config.storage.is_none() {
        match config.output_encoding.to_lowercase().as_str() {
            "json" => {
                let metadata_json = to_string_pretty(&signed_manifest)
                    .map_err(|e| Error::Serialization(e.to_string()))?;
                println!("{metadata_json}");
            }
            "cbor" => {
                let metadata_cbor = serde_cbor::to_vec(&signed_manifest)
                    .map_err(|e| Error::Serialization(e.to_string()))?;
                println!("{}", hex::encode(&metadata_cbor));
            }
            _ => {
                return Err(Error::Validation(format!(
                    "Invalid output encoding '{}'. Valid options are: json, cbor",
                    config.output_encoding
                )));
            }
        }
    }

    // TODO: Is there anything to store regarding the envelope, separate from the manifest?
    // TODO: Lightly tested with filesystem storage.

    // Store manifest if storage is provided
    if let Some(storage) = &config.storage {
        let id = storage.store_manifest(&signed_manifest)?;
        println!("Manifest stored successfully with ID: {id}");
    }

    Ok(())
}

/// Generates C2PA Assertions based on the asset kind and configuration.
///
/// This function creates standardized C2PA assertions including creative work and action assertions
/// that are tailored to the specific type of asset being attested (model, dataset, software, or evaluation).
/// It also optionally includes confidential computing (CC) attestations when enabled.
fn generate_c2pa_assertions(
    config: &ManifestCreationConfig,
    asset_kind: AssetKind,
) -> Result<Vec<Assertion>> {
    // Determine asset-specific values
    let (creative_type, digital_source_type) = match asset_kind {
        AssetKind::Model => (
            "Model".to_string(),
            "http://cv.iptc.org/newscodes/digitalsourcetype/algorithmicMedia".to_string(),
        ),
        AssetKind::Dataset => (
            "Dataset".to_string(),
            "http://cv.iptc.org/newscodes/digitalsourcetype/dataset".to_string(),
        ),
        AssetKind::Software => (
            "Software".to_string(),
            "http://cv.iptc.org/newscodes/digitalsourcetype/software".to_string(),
        ),
        AssetKind::Evaluation => (
            "EvaluationResult".to_string(),
            "http://cv.iptc.org/newscodes/digitalsourcetype/evaluationResult".to_string(),
        ),
    };

    // Create assertions
    let mut assertions = vec![
        Assertion::CreativeWork(CreativeWorkAssertion {
            context: "http://schema.org/".to_string(),
            creative_type,
            author: vec![
                Author {
                    author_type: "Organization".to_string(),
                    name: config
                        .author_org
                        .clone()
                        .unwrap_or_else(|| "Organization".to_string()),
                },
                Author {
                    author_type: "Person".to_string(),
                    name: config
                        .author_name
                        .clone()
                        .unwrap_or_else(|| "Unknown".to_string()),
                },
            ],
        }),
        Assertion::Action(ActionAssertion {
            actions: vec![Action {
                action: match asset_kind {
                    AssetKind::Evaluation => "c2pa.evaluation".to_string(),
                    _ => "c2pa.created".to_string(),
                },
                software_agent: Some(CLAIM_GENERATOR.to_string()),
                parameters: Some(match asset_kind {
                    AssetKind::Evaluation => {
                        // Merge evaluation parameters with standard parameters
                        let mut params = serde_json::json!({
                            "name": config.name,
                            "description": config.description,
                            "author": {
                                "organization": config.author_org,
                                "name": config.author_name
                            }
                        });

                        // Add evaluation-specific parameters if present
                        if let Some(config_params) = &config.custom_fields {
                            if let Some(eval_params) = config_params.get("evaluation") {
                                if let Some(obj) = params.as_object_mut() {
                                    obj.insert(
                                        "model_id".to_string(),
                                        eval_params
                                            .get("model_id")
                                            .cloned()
                                            .unwrap_or(serde_json::Value::Null),
                                    );
                                    obj.insert(
                                        "dataset_id".to_string(),
                                        eval_params
                                            .get("dataset_id")
                                            .cloned()
                                            .unwrap_or(serde_json::Value::Null),
                                    );
                                    obj.insert(
                                        "metrics".to_string(),
                                        eval_params
                                            .get("metrics")
                                            .cloned()
                                            .unwrap_or(serde_json::Value::Null),
                                    );
                                }
                            }
                        }
                        params
                    }
                    AssetKind::Software => {
                        let mut params = serde_json::json!({
                            "name": config.name,
                            "description": config.description,
                            "author": {
                                "organization": config.author_org,
                                "name": config.author_name
                            }
                        });

                        if let Some(software_type) = &config.software_type {
                            params.as_object_mut().unwrap().insert(
                                "software_type".to_string(),
                                serde_json::Value::String(software_type.clone()),
                            );
                        }
                        if let Some(version) = &config.version {
                            params.as_object_mut().unwrap().insert(
                                "version".to_string(),
                                serde_json::Value::String(version.clone()),
                            );
                        }
                        params
                    }
                    // don't need to repeat info for created action assertions that's
                    // already in the CreativeWork assertion
                    _ => serde_json::json!({}),
                }),
                digital_source_type: Some(digital_source_type),
                instance_id: None,
            }],
        }),
    ];

    // if we're creating the manifest in a CC environment, create
    // an assertion for the CC attestation
    if config.with_cc {
        // the assertion contents will depend on the detected platform
        let cc_assertion = get_cc_attestation_assertion().unwrap();

        assertions.push(Assertion::CustomAssertion(cc_assertion));
    }

    Ok(assertions)
}

/// Generates a C2PA claim with ingredients and assertions.
///
/// This function creates a complete C2PA claim by generating ingredients from the provided file paths,
/// sorting them alphabetically (as required by the OpenSSF Model Signing specification), and combining
/// them with generated assertions. The claim includes metadata such as instance ID, creation timestamp,
/// and claim generator information.
fn generate_c2pa_claim(config: &ManifestCreationConfig, asset_kind: AssetKind) -> Result<ClaimV2> {
    // Create ingredients using the helper function
    let mut ingredients = Vec::new();

    for (path, ingredient_name) in config.paths.iter().zip(config.ingredient_names.iter()) {
        // Determine asset type and format based on asset kind
        let format = determine_format(path)?;
        let asset_type = match asset_kind {
            AssetKind::Model => determine_model_type(path)?,
            AssetKind::Dataset => determine_dataset_type(path)?,
            AssetKind::Software => determine_software_type(path)?,
            AssetKind::Evaluation => AssetType::Dataset, // Use Dataset type for evaluation results
        };

        // Use the helper function to create the ingredient
        let ingredient = create_ingredient_from_path_with_algorithm(
            path,
            ingredient_name,
            asset_type,
            format,
            &config.hash_alg,
        )?;
        ingredients.push(ingredient);
    }

    // Per the OMS spec, ingredients must be hashed in alphabetical order of the
    // artifact name, so always canonicalize the order regardless of format
    // because the manifest must provide references to all artifacts needed to
    // recompute the model hash.
    // See https://github.com/sigstore/model-transparency/blob/de2f935ad437218d577a3f39378c482bf3aafcec/src/model_signing/_signing/signing.py#L188-L192
    ingredients.sort_by_key(|ingredient| ingredient.title.to_lowercase());

    let assertions = generate_c2pa_assertions(config, asset_kind)?;

    // Create claim
    Ok(ClaimV2 {
        instance_id: format!("urn:c2pa:{}", Uuid::new_v4()),
        ingredients: ingredients.clone(),
        created_assertions: assertions,
        claim_generator_info: CLAIM_GENERATOR.to_string(),
        signature: None,
        created_at: OffsetDateTimeWrapper(OffsetDateTime::now_utc()),
    })
}

/// Creates a C2PA manifest for a model, dataset, software, or evaluation
fn create_c2pa_manifest(
    config: &ManifestCreationConfig,
    asset_kind: AssetKind,
) -> Result<Manifest> {
    let claim = generate_c2pa_claim(&config, asset_kind)?;

    // Create the manifest
    let mut manifest = Manifest {
        claim_generator: CLAIM_GENERATOR.to_string(),
        title: config.name.clone(),
        instance_id: format!("urn:c2pa:{}", Uuid::new_v4()),
        claim: claim.clone(),
        ingredients: vec![],
        created_at: OffsetDateTimeWrapper(OffsetDateTime::now_utc()),
        cross_references: vec![],
        claim_v2: Some(claim),
        is_active: true,
    };

    if let Some(manifest_ids) = &config.linked_manifests {
        if let Some(storage_backend) = &config.storage {
            for linked_id in manifest_ids {
                match storage_backend
                    .retrieve_manifest(linked_id)?
                    .get_standalone()
                {
                    Ok(linked_manifest) => {
                        // Create a JSON representation of the linked manifest
                        let linked_json = serde_json::to_string(&linked_manifest)
                            .map_err(|e| Error::Serialization(e.to_string()))?;

                        // Create a hash of the linked manifest
                        let linked_hash = hash::calculate_hash(linked_json.as_bytes());

                        // Create a cross-reference
                        let cross_ref = CrossReference {
                            manifest_url: linked_id.clone(),
                            manifest_hash: linked_hash,
                            media_type: Some("application/json".to_string()),
                        };

                        // Add the cross-reference to the manifest
                        manifest.cross_references.push(cross_ref);

                        println!("Added link to manifest: {linked_id}");
                    }
                    Err(e) => {
                        println!("Warning: Could not link to manifest {linked_id}: {e}");
                    }
                }
            }
        } else {
            println!("Warning: Cannot link manifests without a storage backend");
        }
    }
    Ok(manifest)
}

/// Create a C2PA Ingredient from a path
fn create_ingredient_from_path(
    path: &Path,
    name: &str,
    asset_type: AssetType,
    format: String,
) -> Result<Ingredient> {
    create_ingredient_from_path_with_algorithm(
        path,
        name,
        asset_type,
        format,
        &HashAlgorithm::Sha384,
    )
}

/// Create a C2PA Ingredient from a path with a specified hash algorithm
fn create_ingredient_from_path_with_algorithm(
    path: &Path,
    name: &str,
    asset_type: AssetType,
    format: String,
    algorithm: &HashAlgorithm,
) -> Result<Ingredient> {
    let ingredient_data = IngredientData {
        url: format!("file://{}", path.to_string_lossy()),
        alg: algorithm.as_str().to_string(),
        hash: hash::calculate_file_hash_with_algorithm(path, algorithm)
            .map_err(|e| Error::Hash(format!("Failed to compute hash for file: {e}")))?,
        data_types: vec![asset_type],
        linked_ingredient_url: None,
        linked_ingredient_hash: None,
    };

    Ok(Ingredient {
        title: name.to_string(),
        format,
        relationship: "componentOf".to_string(),
        document_id: format!("uuid:{}", Uuid::new_v4()),
        instance_id: format!("uuid:{}", Uuid::new_v4()),
        data: ingredient_data,
        linked_ingredient: None,
        public_key: None,
    })
}

/// Helper function to generate a CC attestation assertion
fn get_cc_attestation_assertion() -> Result<CustomAssertion> {
    let report = match cc_attestation::get_report(false) {
        Ok(r) => r,
        Err(e) => {
            return Err(Error::CCAttestationError(format!(
                "Failed to get attestation: {e}"
            )));
        }
    };

    // detect the underlying CC platform
    let platform = match get_platform_name() {
        Ok(p) => p,
        Err(e) => {
            return Err(Error::CCAttestationError(format!(
                "Error detecting attestation platform: {e}"
            )));
        }
    };

    let cc_assertion = CustomAssertion {
        label: platform,
        data: serde_json::Value::String(report),
    };

    Ok(cc_assertion)
}

// Compute the OMS subject hash as specified in https://github.com/sigstore/model-transparency/blob/de2f935ad437218d577a3f39378c482bf3aafcec/src/model_signing/_signing/signing.py#L181-L186
fn generate_oms_subject_hash(manifest: &Manifest, hash_alg: &HashAlgorithm) -> Result<String> {
    // generate the hash over all ingredient hashes for the model
    if manifest.claim.ingredients.is_empty() {
        return Err(Error::Validation(
            "OMS requires at least one ingredient".to_string(),
        ));
    }

    // Per the OMS spec, the ingredients must be hashed in a canonical order
    // (alphabetical order of artifact name)
    // Since we cannot assume that the ingredients in the manifest are sorted
    // as expected (e.g., during verification), we sort every time we hash.
    let mut ingredients_to_hash = manifest.claim.ingredients.clone();
    ingredients_to_hash.sort_by_key(|ingredient| ingredient.title.to_lowercase());

    let mut ingredient_hashes: Vec<u8> = Vec::new();
    for ingredient in &ingredients_to_hash {
        let raw_bytes = hex::decode(&ingredient.data.hash).map_err(|e| {
            Error::Validation(format!(
                "Invalid hash for ingredient {}: {}",
                ingredient.title, e
            ))
        })?;
        ingredient_hashes.extend_from_slice(&raw_bytes);
    }

    Ok(hash::calculate_hash_with_algorithm(
        &ingredient_hashes,
        hash_alg,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::signing::test_utils::generate_temp_key;
    use std::fs::OpenOptions;
    use std::path::PathBuf;
    use tempfile::TempPath;

    const TEST_ASSET_FILENAME: &str = "empty_test_model_file_not_expected_to_persist.onnx";

    // Helper function to get the module directory (for a predetermined directory in which to create temporary test files)
    fn module_dir() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src")
    }

    fn make_test_manifest_config() -> (tempfile::TempDir, ManifestCreationConfig) {
        let (_secure_key, tmp_key_dir) = generate_temp_key().unwrap();
        let key_path = tmp_key_dir.path().join("test_key.pem");
        // must return the temp_key_dir (temp dirs get deleted when out of scope)
        (
            tmp_key_dir,
            ManifestCreationConfig {
                name: "test-model".to_string(),
                description: Some("A test model".to_string()),
                author_name: Some("Test Author".to_string()),
                author_org: Some("Test Org".to_string()),
                paths: vec![],
                ingredient_names: vec![],
                hash_alg: HashAlgorithm::Sha384,
                key_path: Some(key_path),
                output_encoding: "json".to_string(),
                print: false,
                storage: None,
                with_cc: false,
                linked_manifests: None,
                custom_fields: None,
                software_type: None,
                version: None,
            },
        )
    }

    fn make_test_oms_manifest_config() -> (tempfile::TempDir, PathBuf, ManifestCreationConfig) {
        let (_secure_key, tmp_key_dir) = generate_temp_key().unwrap();
        let key_path = tmp_key_dir.path().join("test_key.pem");
        let asset_dirpath = module_dir();
        let path = asset_dirpath.join(TEST_ASSET_FILENAME);
        // return the temp_dir (avoid deletion due to coming out of scope)
        (
            tmp_key_dir,
            asset_dirpath,
            ManifestCreationConfig {
                name: "test-model".to_string(),
                description: Some("A test model".to_string()),
                author_name: Some("Test Author".to_string()),
                author_org: Some("Test Org".to_string()),
                paths: vec![path],
                ingredient_names: vec!["Test model ingredient".to_string()], // OMS requires at least one ingredient
                hash_alg: HashAlgorithm::Sha384,
                key_path: Some(key_path),
                output_encoding: "json".to_string(),
                print: false,
                storage: None,
                with_cc: false,
                linked_manifests: None,
                custom_fields: None,
                software_type: None,
                version: None,
            },
        )
    }

    #[test]
    fn test_generate_c2pa_assertions() {
        let (_tmp_key_dir, config) = make_test_manifest_config();

        let assertions = generate_c2pa_assertions(&config, AssetKind::Model).unwrap();
        assert!(!assertions.is_empty()); // Should have at least the CreativeWork assertion
    }

    #[test]
    fn test_generate_c2pa_claim() {
        let (_tmp_key_dir, config) = make_test_manifest_config();
        let claim = generate_c2pa_claim(&config, AssetKind::Model).unwrap();
        assert!(claim.instance_id.starts_with("urn:c2pa:"));
        assert_eq!(claim.claim_generator_info, "atlas-cli:0.3.0");
    }

    #[test]
    fn test_create_manifest() -> Result<()> {
        let (_tmp_key_dir, config) = make_test_manifest_config();
        let result = create_manifest(config, AssetKind::Model);
        assert!(result.is_ok()); // Should succeed even with no ingredients

        Ok(())
    }

    #[test]
    fn test_create_oms_manifest() -> Result<()> {
        let (_tmp_key_dir, asset_dirpath, config) = make_test_oms_manifest_config();
        let asset_path = asset_dirpath.join(TEST_ASSET_FILENAME);
        let _file = OpenOptions::new()
            .write(true)
            .create_new(true) // Ensure if file already exists that we do not overwrite it
            .open(&asset_path)?;
        let _temp_path = TempPath::from_path(asset_path); // Ensure the file is deleted after the test
        let result = create_oms_manifest(config);
        assert!(
            result.is_ok(),
            "create_oms_manifest failed with error: {:#?}",
            result.err()
        ); // Should succeed with the provided key

        Ok(())
    }

    #[test]
    fn test_create_oms_manifest_no_key() {
        let (_dir, _asset_dirpath, mut config) = make_test_oms_manifest_config();
        config.key_path = None; // Remove the key path to simulate missing key
        let result = create_oms_manifest(config);
        assert!(result.is_err()); // Should fail because OMS requires a signing key
    }
}
