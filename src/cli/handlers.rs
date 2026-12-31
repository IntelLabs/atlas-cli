use crate::error::{Error, Result};

use super::commands::{
    CCAttestationCommands, DatasetCommands, EvaluationCommands, ManifestCommands, ModelCommands,
    PipelineCommands, RekorCommands, SoftwareCommands,
};
use crate::cc_attestation;
use crate::manifest;
use crate::manifest::config::ManifestCreationConfig;
use crate::slsa;
use crate::storage::database::DatabaseStorage;
use crate::storage::filesystem::FilesystemStorage;
use crate::storage::rekor::RekorStorage;

use crate::StorageBackend;
use std::path::PathBuf;

fn build_rekor_storage(
    url: String,
    key: &Option<PathBuf>,
    cert: &Option<PathBuf>,
    fulcio: bool,
    oidc_token: &Option<String>,
) -> Result<RekorStorage> {
    let mut storage = RekorStorage::new_with_url(url)?.with_key(key.clone());
    if fulcio {
        let token = oidc_token.as_ref().ok_or_else(|| {
            Error::Validation("--oidc-token is required when --fulcio is set".to_string())
        })?;
        storage = storage.with_fulcio(token.clone());
    } else {
        storage = storage.with_cert(cert.clone());
    }
    Ok(storage)
}

pub fn handle_dataset_command(cmd: DatasetCommands) -> Result<()> {
    let _storage = RekorStorage::new()?;
    match cmd {
        DatasetCommands::Create {
            paths,
            ingredient_names,
            name,
            author_org,
            author_name,
            description,
            linked_manifests,
            storage_type,
            storage_url,
            print,
            encoding,
            key,
            cert,
            fulcio,
            oidc_token,
            hash_alg,
            with_tdx,
        } => {
            let storage: Option<&'static dyn StorageBackend> = match storage_type.as_str() {
                "database" => {
                    let db_storage = Box::new(DatabaseStorage::new(*storage_url.clone())?);
                    Some(Box::leak(db_storage))
                }
                "rekor" => {
                    let rekor_storage = Box::new(build_rekor_storage(
                        *storage_url.clone(),
                        &key,
                        &cert,
                        fulcio,
                        &oidc_token,
                    )?);
                    Some(Box::leak(rekor_storage))
                }
                "local-fs" => {
                    let fs_storage = Box::new(FilesystemStorage::new(storage_url.as_str())?);
                    Some(Box::leak(fs_storage))
                }
                _ => None,
            };

            let config = ManifestCreationConfig {
                paths,
                ingredient_names,
                name,
                author_org,
                author_name,
                description,
                linked_manifests,
                storage,
                print,
                output_encoding: encoding,
                key_path: key,
                hash_alg: hash_alg.to_cose_algorithm(),
                with_cc: with_tdx,
                software_type: None,
                version: None,
                custom_fields: None,
            };

            manifest::create::create_dataset_manifest(config)
        }
        DatasetCommands::List {
            storage_type,
            storage_url,
        } => {
            let storage: Box<dyn StorageBackend> = match storage_type.as_str() {
                "database" => Box::new(DatabaseStorage::new(*storage_url.clone())?),
                "rekor" => Box::new(RekorStorage::new_with_url(*storage_url.clone())?),
                "local-fs" => Box::new(FilesystemStorage::new(storage_url.as_str())?),
                _ => return Err(Error::Validation("Invalid storage type".to_string())),
            };

            manifest::list_manifests(storage.as_ref(), Some(manifest::AssetKind::Evaluation))
        }
        DatasetCommands::Verify {
            id,
            storage_type,
            storage_url,
        } => {
            let storage: Box<dyn StorageBackend> = match storage_type.as_str() {
                "database" => Box::new(DatabaseStorage::new(*storage_url.clone())?),
                "rekor" => Box::new(RekorStorage::new_with_url(*storage_url.clone())?),
                "local-fs" => Box::new(FilesystemStorage::new(storage_url.as_str())?),
                _ => return Err(Error::Validation("Invalid storage type".to_string())),
            };

            manifest::verify::verify_manifest(&id, storage.as_ref())
        }
    }
}

pub fn handle_model_command(cmd: ModelCommands) -> Result<()> {
    let _storage = RekorStorage::new()?;
    match cmd {
        ModelCommands::Create {
            paths,
            ingredient_names,
            name,
            author_org,
            author_name,
            description,
            linked_manifests,
            storage_type,
            storage_url,
            print,
            encoding,
            format,
            key,
            cert,
            fulcio,
            oidc_token,
            hash_alg,
            with_tdx,
        } => {
            let storage: Option<&'static dyn StorageBackend> = match storage_type.as_str() {
                "database" => {
                    let db_storage = Box::new(DatabaseStorage::new(*storage_url.clone())?);
                    Some(Box::leak(db_storage))
                }
                "rekor" => {
                    let rekor_storage = Box::new(build_rekor_storage(
                        *storage_url.clone(),
                        &key,
                        &cert,
                        fulcio,
                        &oidc_token,
                    )?);
                    Some(Box::leak(rekor_storage))
                }
                "local-fs" => {
                    let fs_storage = Box::new(FilesystemStorage::new(storage_url.as_str())?);
                    Some(Box::leak(fs_storage))
                }
                _ => None,
            };

            let config = ManifestCreationConfig {
                paths,
                ingredient_names,
                name,
                author_org,
                author_name,
                description,
                linked_manifests,
                storage,
                print,
                output_encoding: encoding,
                key_path: key,
                hash_alg: hash_alg.to_cose_algorithm(),
                with_cc: with_tdx,
                software_type: None,
                version: None,
                custom_fields: None,
            };

            match format.to_lowercase().as_str() {
                "standalone" => manifest::create::create_model_manifest(config),
                "oms" => manifest::create::create_oms_manifest(config),
                _ => {
                    return Err(Error::InitializationError(
                        "Unsupported output format".to_string(),
                    ));
                }
            }
        }
        ModelCommands::List {
            storage_type,
            storage_url,
        } => {
            let storage: Box<dyn StorageBackend> = match storage_type.as_str() {
                "database" => Box::new(DatabaseStorage::new(*storage_url.clone())?),
                "rekor" => Box::new(RekorStorage::new_with_url(*storage_url.clone())?),
                "local-fs" => Box::new(FilesystemStorage::new(storage_url.as_str())?),
                _ => return Err(Error::Validation("Invalid storage type".to_string())),
            };
            manifest::list_manifests(storage.as_ref(), Some(manifest::AssetKind::Model))
        }
        ModelCommands::Verify {
            id,
            storage_type,
            storage_url,
        } => {
            let storage: Box<dyn StorageBackend> = match storage_type.as_str() {
                "database" => Box::new(DatabaseStorage::new(*storage_url.clone())?),
                "rekor" => Box::new(RekorStorage::new_with_url(*storage_url.clone())?),
                "local-fs" => Box::new(FilesystemStorage::new(storage_url.as_str())?),
                _ => return Err(Error::Validation("Invalid storage type".to_string())),
            };

            manifest::verify::verify_manifest(&id, storage.as_ref())
        }
        ModelCommands::LinkDataset {
            model_id,
            dataset_id,
            storage_type,
            storage_url,
        } => {
            let storage: Box<dyn StorageBackend> = match storage_type.as_str() {
                "database" => Box::new(DatabaseStorage::new(*storage_url.clone())?),
                "rekor" => Box::new(RekorStorage::new_with_url(*storage_url.clone())?),
                "local-fs" => Box::new(FilesystemStorage::new(storage_url.as_str())?),
                _ => return Err(Error::Validation("Invalid storage type".to_string())),
            };

            let updated_manifest =
                manifest::link::link_dataset_to_model(&model_id, &dataset_id, storage.as_ref())?;

            println!("Successfully linked dataset {dataset_id} to model {model_id}");
            println!("Updated manifest ID: {}", updated_manifest.instance_id);

            Ok(())
        }
    }
}

pub fn handle_manifest_command(cmd: ManifestCommands) -> Result<()> {
    match cmd {
        ManifestCommands::Link {
            source,
            target,
            storage_type,
            storage_url,
        } => {
            let storage: Box<dyn StorageBackend> = match storage_type.as_str() {
                "database" => Box::new(DatabaseStorage::new(*storage_url.clone())?),
                "rekor" => Box::new(RekorStorage::new_with_url(*storage_url.clone())?),
                "local-fs" => Box::new(FilesystemStorage::new(storage_url.as_str())?),
                _ => return Err(Error::Validation("Invalid storage type".to_string())),
            };

            manifest::link::link_manifests(&source, &target, &*storage)
        }
        ManifestCommands::Show {
            id,
            storage_type,
            storage_url,
        } => {
            let storage: Box<dyn StorageBackend> = match storage_type.as_str() {
                "database" => Box::new(DatabaseStorage::new(*storage_url.clone())?),
                "rekor" => Box::new(RekorStorage::new_with_url(*storage_url.clone())?),
                "local-fs" => Box::new(FilesystemStorage::new(storage_url.as_str())?),
                _ => return Err(Error::Validation("Invalid storage type".to_string())),
            };

            manifest::show_manifest(&id, &*storage)
        }
        ManifestCommands::Validate {
            id,
            storage_type,
            storage_url,
        } => {
            let storage: Box<dyn StorageBackend> = match storage_type.as_str() {
                "database" => Box::new(DatabaseStorage::new(*storage_url.clone())?),
                "rekor" => Box::new(RekorStorage::new_with_url(*storage_url.clone())?),
                "local-fs" => Box::new(FilesystemStorage::new(storage_url.as_str())?),
                _ => return Err(Error::Validation("Invalid storage type".to_string())),
            };

            manifest::verify::validate_linked_manifests(&id, &*storage)
        }
        ManifestCommands::VerifyLink {
            source,
            target,
            storage_type,
            storage_url,
        } => {
            let storage: Box<dyn StorageBackend> = match storage_type.as_str() {
                "database" => Box::new(DatabaseStorage::new(*storage_url.clone())?),
                "rekor" => Box::new(RekorStorage::new_with_url(*storage_url.clone())?),
                "local-fs" => Box::new(FilesystemStorage::new(storage_url.as_str())?),
                _ => return Err(Error::Validation("Invalid storage type".to_string())),
            };

            let result = manifest::verify::verify_manifest_link(&source, &target, &*storage)?;
            if result {
                println!("Link verification successful");
                Ok(())
            } else {
                Err(Error::Validation("Link verification failed".to_string()))
            }
        }
        ManifestCommands::Export {
            id,
            storage_type,
            storage_url,
            encoding,
            output,
            max_depth,
        } => {
            let storage: Box<dyn StorageBackend> = match storage_type.as_str() {
                "database" => Box::new(DatabaseStorage::new(*storage_url.clone())?),
                "rekor" => Box::new(RekorStorage::new_with_url(*storage_url.clone())?),
                "local-fs" => Box::new(FilesystemStorage::new(storage_url.as_str())?),
                _ => return Err(Error::Validation("Invalid storage type".to_string())),
            };

            manifest::provenance_graph::export_provenance(
                &id,
                &*storage,
                encoding.as_str(),
                output.as_deref(),
                max_depth,
            )
        }
    }
}

pub fn handle_evaluation_command(cmd: EvaluationCommands) -> Result<()> {
    match cmd {
        EvaluationCommands::Create {
            path,
            name,
            model_id,
            dataset_id,
            metrics,
            author_org,
            author_name,
            description,
            storage_type,
            storage_url,
            print,
            encoding,
            key,
            cert,
            fulcio,
            oidc_token,
            hash_alg,
        } => {
            let storage: Option<&'static dyn StorageBackend> = match storage_type.as_str() {
                "database" => {
                    let db_storage = Box::new(DatabaseStorage::new(*storage_url.clone())?);
                    Some(Box::leak(db_storage))
                }
                "rekor" => {
                    let rekor_storage = Box::new(build_rekor_storage(
                        *storage_url.clone(),
                        &key,
                        &cert,
                        fulcio,
                        &oidc_token,
                    )?);
                    Some(Box::leak(rekor_storage))
                }
                "local-fs" => {
                    let fs_storage = Box::new(FilesystemStorage::new(storage_url.as_str())?);
                    Some(Box::leak(fs_storage))
                }
                _ => None,
            };

            let config = ManifestCreationConfig {
                paths: vec![path],
                ingredient_names: vec!["Evaluation Results".to_string()],
                name,
                author_org,
                author_name,
                description,
                linked_manifests: None,
                storage,
                print,
                output_encoding: encoding,
                key_path: key,
                hash_alg: hash_alg.to_cose_algorithm(),
                with_cc: false,
                software_type: None,
                version: None,
                custom_fields: None,
            };

            manifest::evaluation::create_evaluation_manifest(config, model_id, dataset_id, metrics)
        }
        EvaluationCommands::List {
            storage_type,
            storage_url,
        } => {
            let storage: Box<dyn StorageBackend> = match storage_type.as_str() {
                "database" => Box::new(DatabaseStorage::new(*storage_url.clone())?),
                "rekor" => Box::new(RekorStorage::new_with_url(*storage_url.clone())?),
                "local-fs" => Box::new(FilesystemStorage::new(storage_url.as_str())?),
                _ => return Err(Error::Validation("Invalid storage type".to_string())),
            };

            manifest::evaluation::list_evaluation_manifests(storage.as_ref())
        }
        EvaluationCommands::Verify {
            id,
            storage_type,
            storage_url,
        } => {
            let storage: Box<dyn StorageBackend> = match storage_type.as_str() {
                "database" => Box::new(DatabaseStorage::new(*storage_url.clone())?),
                "rekor" => Box::new(RekorStorage::new_with_url(*storage_url.clone())?),
                "local-fs" => Box::new(FilesystemStorage::new(storage_url.as_str())?),
                _ => return Err(Error::Validation("Invalid storage type".to_string())),
            };

            manifest::evaluation::verify_evaluation_manifest(&id, storage.as_ref())
        }
    }
}

pub fn handle_cc_attestation_command(cmd: CCAttestationCommands) -> Result<()> {
    match cmd {
        CCAttestationCommands::Show => {
            let _r = cc_attestation::get_report(true).unwrap();
            Ok(())
        }

        CCAttestationCommands::GetLaunchMeasurement => {
            let m = cc_attestation::get_launch_measurement().unwrap();
            println!("Launch measurement raw bytes: 0x{}", hex::encode(m));
            Ok(())
        }

        CCAttestationCommands::VerifyLaunch { host_platform } => {
            let result = cc_attestation::verify_launch_endorsement(&host_platform).unwrap();
            if result {
                println!(
                    "Passed: launch endorsement verification for {host_platform} host platform"
                );
            } else {
                println!(
                    "Failed: launch endorsement verification for {host_platform} host platform"
                );
            }
            Ok(())
        }
    }
}

pub fn handle_software_command(cmd: SoftwareCommands) -> Result<()> {
    match cmd {
        SoftwareCommands::Create {
            paths,
            ingredient_names,
            name,
            software_type,
            version,
            author_org,
            author_name,
            description,
            linked_manifests,
            storage_type,
            storage_url,
            print,
            encoding,
            key,
            cert,
            fulcio,
            oidc_token,
            hash_alg,
            with_tdx,
        } => {
            let storage: Option<&'static dyn StorageBackend> = match storage_type.as_str() {
                "database" => {
                    let db_storage = Box::new(DatabaseStorage::new(*storage_url.clone())?);
                    Some(Box::leak(db_storage))
                }
                "rekor" => {
                    let rekor_storage = Box::new(build_rekor_storage(
                        *storage_url.clone(),
                        &key,
                        &cert,
                        fulcio,
                        &oidc_token,
                    )?);
                    Some(Box::leak(rekor_storage))
                }
                "local-fs" => {
                    let fs_storage = Box::new(FilesystemStorage::new(storage_url.as_str())?);
                    Some(Box::leak(fs_storage))
                }
                _ => None,
            };

            let config = ManifestCreationConfig {
                paths,
                ingredient_names,
                name,
                author_org,
                author_name,
                description,
                linked_manifests,
                storage,
                print,
                output_encoding: encoding,
                key_path: key,
                hash_alg: hash_alg.to_cose_algorithm(),
                with_cc: with_tdx,
                software_type: Some(software_type.clone()),
                version: version.clone(),
                custom_fields: None,
            };

            manifest::create::create_software_manifest(config, software_type, version)
        }
        SoftwareCommands::List {
            storage_type,
            storage_url,
        } => {
            let storage: Box<dyn StorageBackend> = match storage_type.as_str() {
                "database" => Box::new(DatabaseStorage::new(*storage_url.clone())?),
                "rekor" => Box::new(RekorStorage::new_with_url(*storage_url.clone())?),
                "local-fs" => Box::new(FilesystemStorage::new(storage_url.as_str())?),
                _ => return Err(Error::Validation("Invalid storage type".to_string())),
            };

            manifest::list_manifests(storage.as_ref(), Some(manifest::AssetKind::Software))
        }
        SoftwareCommands::Verify {
            id,
            storage_type,
            storage_url,
        } => {
            let storage: Box<dyn StorageBackend> = match storage_type.as_str() {
                "database" => Box::new(DatabaseStorage::new(*storage_url.clone())?),
                "rekor" => Box::new(RekorStorage::new_with_url(*storage_url.clone())?),
                "local-fs" => Box::new(FilesystemStorage::new(storage_url.as_str())?),
                _ => return Err(Error::Validation("Invalid storage type".to_string())),
            };

            manifest::verify::verify_manifest(&id, storage.as_ref())
        }
        SoftwareCommands::LinkModel {
            software_id,
            model_id,
            storage_type,
            storage_url,
        } => {
            let storage: Box<dyn StorageBackend> = match storage_type.as_str() {
                "database" => Box::new(DatabaseStorage::new(*storage_url.clone())?),
                "rekor" => Box::new(RekorStorage::new_with_url(*storage_url.clone())?),
                "local-fs" => Box::new(FilesystemStorage::new(storage_url.as_str())?),
                _ => return Err(Error::Validation("Invalid storage type".to_string())),
            };

            // Link software to model
            manifest::link::link_manifests(&model_id, &software_id, storage.as_ref())
        }
        SoftwareCommands::LinkDataset {
            software_id,
            dataset_id,
            storage_type,
            storage_url,
        } => {
            let storage: Box<dyn StorageBackend> = match storage_type.as_str() {
                "database" => Box::new(DatabaseStorage::new(*storage_url.clone())?),
                "rekor" => Box::new(RekorStorage::new_with_url(*storage_url.clone())?),
                "local-fs" => Box::new(FilesystemStorage::new(storage_url.as_str())?),
                _ => return Err(Error::Validation("Invalid storage type".to_string())),
            };

            // Link software to dataset
            manifest::link::link_manifests(&dataset_id, &software_id, storage.as_ref())
        }
    }
}

pub fn handle_rekor_command(cmd: RekorCommands) -> Result<()> {
    match cmd {
        RekorCommands::Verify {
            uuid,
            manifest,
            rekor_url,
        } => {
            let manifest_bytes = std::fs::read(&manifest).map_err(|e| {
                Error::Storage(format!(
                    "Failed to read manifest file {}: {e}",
                    manifest.display()
                ))
            })?;

            let storage = RekorStorage::new_with_url(rekor_url)?;
            let result = storage.verify_manifest(&manifest_bytes, &uuid)?;

            println!("Rekor Verification Result:");
            println!("  Log index:       {}", result.log_index);
            println!("  Integrated time: {}", result.integrated_time);
            if let Some(identity) = &result.signer_identity {
                println!("  Signer identity: {identity}");
            }
            println!(
                "  Payload hash:    {}",
                if result.payload_hash_match {
                    "MATCH"
                } else {
                    "MISMATCH"
                }
            );
            println!(
                "  Signature:       {}",
                if result.signature_valid {
                    "VALID"
                } else {
                    "INVALID"
                }
            );

            if result.payload_hash_match && result.signature_valid {
                println!("\nVerification PASSED: manifest matches Rekor entry.");
                Ok(())
            } else {
                Err(Error::Validation(
                    "Verification FAILED: manifest does not match Rekor entry.".to_string(),
                ))
            }
        }
        RekorCommands::Get { uuid, rekor_url } => {
            let storage = RekorStorage::new_with_url(rekor_url)?;
            let entry = storage.get_rekor_entry(&uuid)?;

            println!("Rekor Entry:");
            let uuid_str = entry.uuid.to_string();
            let masked_uuid = if uuid_str.len() > 12 {
                format!("{}...{}", &uuid_str[..8], &uuid_str[uuid_str.len() - 4..])
            } else {
                "[REDACTED]".to_string()
            };
            println!("  UUID:            {}", masked_uuid);
            println!("  Log index:       {}", entry.log_index);
            println!("  Integrated time: {}", entry.integrated_time);
            println!("  Log ID:          {}", entry.log_id);

            Ok(())
        }
    }
}

pub fn handle_pipeline_command(cmd: PipelineCommands) -> Result<()> {
    match cmd {
        PipelineCommands::GenerateProvenance {
            inputs,
            pipeline,
            products,
            key,
            hash_alg,
            encoding,
            print,
            storage_type,
            storage_url,
            with_tdx,
        } => {
            let storage: Option<&'static dyn StorageBackend> = match storage_type.as_str() {
                "local-fs" => {
                    let fs_storage = Box::new(FilesystemStorage::new(storage_url.as_str())?);
                    Some(Box::leak(fs_storage))
                }
                _ => None,
            };

            slsa::cli::generate_build_provenance(
                inputs,
                pipeline,
                products,
                key,
                hash_alg.to_cose_algorithm(),
                encoding,
                print,
                storage,
                with_tdx,
            )
        }
    }
}
