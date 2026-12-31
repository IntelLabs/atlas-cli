use crate::error::{Error, Result};
use crate::storage::traits::StorageBackend;
use crate::manifest::{determine_manifest_type,  manifest_type_to_string};
use std::collections::{HashMap,HashSet};
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::fs::File;
use crate::cc_attestation::mock::MockReport;

#[derive(Debug, Serialize, Deserialize)]
pub struct ManifestNode {
    pub id: String,
    pub title: String,
    pub manifest_type: String,
    pub created_at: String,
    pub ingredients: Vec<String>,
    pub assertions: Vec<AssertionInfo>,
    pub references: Vec<ReferenceInfo>,
    pub signature: Option<bool>,
}

/// Simplified representation of an assertion for export
#[derive(Debug, Serialize, Deserialize)]
pub struct AssertionInfo {
    pub type_name: String,
    pub details: serde_json::Value,
}

/// Simplified representation of a cross-reference for export
#[derive(Debug, Serialize, Deserialize)]
pub struct ReferenceInfo {
    pub target_id: String,
    pub relation_type: String, // "references", "isReferencedBy", etc.
}

/// Full provenance graph representation
#[derive(Debug, Serialize, Deserialize)]
pub struct ProvenanceGraph {
    pub root_id: String,
    pub nodes: HashMap<String, ManifestNode>,
    pub edges: Vec<Edge>,
}

/// Edge in the provenance graph
#[derive(Debug, Serialize, Deserialize)]
pub struct Edge {
    pub source: String,
    pub target: String,
    pub relation_type: String,
}

/// Export the full provenance graph for a manifest
pub fn export_provenance(
    id: &str,
    storage: &(impl StorageBackend + ?Sized),
    format: &str,
    output_path: Option<&str>,
    max_depth: u32,
) -> Result<()> {
    // Retrieve the root manifest, we just care if exisit, so _
    let _root_manifest = match storage.retrieve_manifest(id) {
        Ok(manifest) => manifest,
        Err(e) => {
            return Err(Error::Manifest(format!(
                "Failed to retrieve root manifest {id}: {e}"
            )));
        }
    };

    // Initialize provenance graph data structure
    let mut graph = ProvenanceGraph {
        root_id: id.to_string(),
        nodes: HashMap::new(),
        edges: Vec::new(),
    };

    // Keep track of visited manifests to avoid cycles
    let mut visited = HashSet::new();

    // Build the graph recursively starting from the root manifest
    build_provenance_graph(id, storage, &mut graph, &mut visited, max_depth, 0)?;

    // Serialize the graph based on the requested format
    let serialized = match format.to_lowercase().as_str() {
        "json" => serde_json::to_string_pretty(&graph)
            .map_err(|e| Error::Serialization(format!("Failed to serialize to JSON: {e}")))?,
        "yaml" => {
            #[cfg(feature = "yaml")]
            {
                serde_yaml::to_string(&graph).map_err(|e| {
                    Error::Serialization(format!("Failed to serialize to YAML: {e}"))
                })?
            }

            #[cfg(not(feature = "yaml"))]
            {
                return Err(Error::Validation("YAML format not supported. Add serde_yaml to dependencies and enable the 'yaml' feature.".to_string()));
            }
        }
        _ => {
            return Err(Error::Validation(format!(
                "Invalid output format '{format}'. Valid options are: json, yaml"
            )));
        }
    };

    // Output the serialized graph
    if let Some(path) = output_path {
        let mut file = File::create(path).map_err(Error::Io)?;
        file.write_all(serialized.as_bytes()).map_err(Error::Io)?;
        println!("Provenance graph exported to: {path}");
    } else {
        // Print to stdout
        println!("{serialized}");
    }

    Ok(())
}

/// Recursively build the provenance graph
fn build_provenance_graph(
    id: &str,
    storage: &(impl StorageBackend + ?Sized),
    graph: &mut ProvenanceGraph,
    visited: &mut HashSet<String>,
    max_depth: u32,
    current_depth: u32,
) -> Result<()> {
    // Check if we've already visited this manifest or exceeded max depth
    if visited.contains(id) || current_depth > max_depth {
        return Ok(());
    }

    // Mark as visited
    visited.insert(id.to_string());

    // Retrieve the manifest
    let manifest = match storage.retrieve_manifest(id) {
        Ok(metadata) => {
	    metadata.get_standalone()?
	},
        Err(e) => {
            return Err(Error::Manifest(format!(
                "Failed to retrieve manifest {id}: {e}"
            )));
        }
    };

    // Determine manifest type using the new function
    let manifest_type = determine_manifest_type(&manifest);

    // Extract assertions
    let mut assertions = Vec::new();
    if let Some(claim) = &manifest.claim_v2 {
        for assertion in &claim.created_assertions {
            let details = extract_assertion_details(assertion);
            let type_name = match assertion {
                atlas_c2pa_lib::assertion::Assertion::CreativeWork(_) => "CreativeWork",
                atlas_c2pa_lib::assertion::Assertion::Action(_) => "Action",
                atlas_c2pa_lib::assertion::Assertion::DoNotTrain(_) => "DoNotTrain",
                atlas_c2pa_lib::assertion::Assertion::CustomAssertion(_) => "TrustedHardware",
                _ => "Other",
            };
            assertions.push(AssertionInfo {
                type_name: type_name.to_string(),
                details,
            });
        }
    }

    // Extract ingredient IDs
    let ingredient_ids = manifest
        .ingredients
        .iter()
        .map(|ingredient| ingredient.instance_id.clone())
        .collect::<Vec<String>>();

    // Create node for this manifest
    let node = ManifestNode {
        id: id.to_string(),
        title: manifest.title.clone(),
        manifest_type: manifest_type_to_string(&manifest_type),
        created_at: manifest.created_at.0.to_string(),
        ingredients: ingredient_ids,
        assertions,
        references: Vec::new(), // Will populate below
        signature: manifest.claim_v2.as_ref().map(|c| c.signature.is_some()),
    };

    // Add node to graph
    graph.nodes.insert(id.to_string(), node);

    // Process cross-references
    for cross_ref in &manifest.cross_references {
        let target_id = &cross_ref.manifest_url;

        // Add references to the node
        if let Some(node) = graph.nodes.get_mut(id) {
            node.references.push(ReferenceInfo {
                target_id: target_id.clone(),
                relation_type: "references".to_string(),
            });
        }

        // Add edge to the graph
        graph.edges.push(Edge {
            source: id.to_string(),
            target: target_id.clone(),
            relation_type: "references".to_string(),
        });

        // Recursively process the referenced manifest
        build_provenance_graph(
            target_id,
            storage,
            graph,
            visited,
            max_depth,
            current_depth + 1,
        )?;

        // Add backward edge for the referenced manifest
        if let Some(node) = graph.nodes.get_mut(target_id) {
            node.references.push(ReferenceInfo {
                target_id: id.to_string(),
                relation_type: "isReferencedBy".to_string(),
            });
        }

        // Add backward edge to the graph
        graph.edges.push(Edge {
            source: target_id.clone(),
            target: id.to_string(),
            relation_type: "isReferencedBy".to_string(),
        });
    }

    Ok(())
}

/// Extract details from an assertion in a simplified form
fn extract_assertion_details(
    assertion: &atlas_c2pa_lib::assertion::Assertion,
) -> serde_json::Value {
    match assertion {
        atlas_c2pa_lib::assertion::Assertion::CreativeWork(creative) => {
            serde_json::json!({
                "creative_type": creative.creative_type,
                "authors": creative.author.iter().map(|a| {
                    serde_json::json!({
                        "type": a.author_type,
                        "name": a.name,
                    })
                }).collect::<Vec<_>>(),
            })
        }
        atlas_c2pa_lib::assertion::Assertion::Action(action) => {
            serde_json::json!({
                "actions": action.actions.iter().map(|a| {
                    let mut action_obj = serde_json::json!({
                        "action": a.action,
                    });

                    if let Some(agent) = &a.software_agent {
                        action_obj.as_object_mut().unwrap().insert(
                            "software_agent".to_string(),
                            serde_json::Value::String(agent.clone())
                        );
                    }

                    if let Some(params) = &a.parameters {
                        action_obj.as_object_mut().unwrap().insert(
                            "parameters".to_string(),
                            params.clone()
                        );
                    }

                    action_obj
                }).collect::<Vec<_>>(),
            })
        }
        atlas_c2pa_lib::assertion::Assertion::DoNotTrain(do_not_train) => {
            serde_json::json!({
                "reason": do_not_train.reason,
                "enforced": do_not_train.enforced,
            })
        }
        atlas_c2pa_lib::assertion::Assertion::CustomAssertion(custom) => {
            let r_str = custom.data.as_str().unwrap();
            let r: MockReport = serde_json::from_str(r_str).unwrap();
            serde_json::json!({
                "label": custom.label,
                "data": r,
            })
        }
        _ => serde_json::json!({"type": "Unknown"}),
    }
}
