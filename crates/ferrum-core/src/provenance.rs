// SPDX-License-Identifier: Apache-2.0
//! Data provenance and lineage: DRS objects <-> WES runs as a queryable DAG.

use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

/// Node type in the provenance graph.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum NodeType {
    DrsObject,
    WesRun,
}

impl NodeType {
    pub fn as_str(&self) -> &'static str {
        match self {
            NodeType::DrsObject => "drs_object",
            NodeType::WesRun => "wes_run",
        }
    }
}

impl std::str::FromStr for NodeType {
    type Err = std::convert::Infallible;
    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        Ok(match s {
            "wes_run" => NodeType::WesRun,
            _ => NodeType::DrsObject,
        })
    }
}

/// Edge type: input (run consumed object), output (run produced object), derived_from (object derived from another).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum EdgeType {
    Input,
    Output,
    DerivedFrom,
}

impl EdgeType {
    pub fn as_str(&self) -> &'static str {
        match self {
            EdgeType::Input => "input",
            EdgeType::Output => "output",
            EdgeType::DerivedFrom => "derived_from",
        }
    }
}

impl std::str::FromStr for EdgeType {
    type Err = std::convert::Infallible;
    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        Ok(match s {
            "output" => EdgeType::Output,
            "derived_from" => EdgeType::DerivedFrom,
            _ => EdgeType::Input,
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ProvenanceEdge {
    pub id: String,
    pub from_type: NodeType,
    pub from_id: String,
    pub to_type: NodeType,
    pub to_id: String,
    pub edge_type: EdgeType,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "crate::timefmt::serde_utc_opt"
    )]
    pub created_at: Option<OffsetDateTime>,
    #[serde(default)]
    pub metadata: serde_json::Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ProvenanceNode {
    DrsObject {
        id: String,
        name: Option<String>,
        size: i64,
        mime_type: Option<String>,
        #[serde(default, with = "crate::timefmt::serde_utc_opt")]
        created_at: Option<OffsetDateTime>,
    },
    WesRun {
        id: String,
        workflow_type: Option<String>,
        workflow_url: Option<String>,
        state: Option<String>,
        #[serde(default, with = "crate::timefmt::serde_utc_opt")]
        created_at: Option<OffsetDateTime>,
    },
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ProvenanceGraph {
    pub nodes: Vec<ProvenanceNode>,
    pub edges: Vec<ProvenanceEdge>,
}

impl ProvenanceGraph {
    /// Serialize to Mermaid flowchart syntax.
    pub fn to_mermaid(&self) -> String {
        let mut lines = vec!["flowchart LR".to_string()];
        let node_id = |ty: &NodeType, id: &str| format!("{}_{}", ty.as_str(), id.replace('-', "_"));
        for n in &self.nodes {
            let (id, label) = match n {
                ProvenanceNode::DrsObject { id, name, .. } => (
                    node_id(&NodeType::DrsObject, id),
                    name.as_deref().unwrap_or(id).replace('"', "'"),
                ),
                ProvenanceNode::WesRun {
                    id,
                    workflow_type,
                    workflow_url,
                    ..
                } => {
                    let lbl = workflow_type
                        .as_deref()
                        .or(workflow_url.as_deref())
                        .unwrap_or(id);
                    (node_id(&NodeType::WesRun, id), lbl.replace('"', "'"))
                }
            };
            lines.push(format!("  {}[\"{}\"]", id, label));
        }
        for e in &self.edges {
            let from = node_id(&e.from_type, &e.from_id);
            let to = node_id(&e.to_type, &e.to_id);
            lines.push(format!("  {} -->|{}| {}", from, e.edge_type.as_str(), to));
        }
        lines.join("\n")
    }

    /// Serialize to Graphviz DOT format.
    pub fn to_dot(&self) -> String {
        let mut lines = vec![
            "digraph provenance {".to_string(),
            "  rankdir=LR;".to_string(),
        ];
        let node_id = |ty: &NodeType, id: &str| format!("{}_{}", ty.as_str(), id.replace('-', "_"));
        for n in &self.nodes {
            let (id, label, shape) = match n {
                ProvenanceNode::DrsObject { id, name, .. } => (
                    node_id(&NodeType::DrsObject, id),
                    name.as_deref().unwrap_or(id).replace('"', "\\\""),
                    "box",
                ),
                ProvenanceNode::WesRun {
                    id,
                    workflow_type,
                    workflow_url,
                    ..
                } => {
                    let lbl = workflow_type
                        .as_deref()
                        .or(workflow_url.as_deref())
                        .unwrap_or(id);
                    (
                        node_id(&NodeType::WesRun, id),
                        lbl.replace('"', "\\\""),
                        "ellipse",
                    )
                }
            };
            lines.push(format!("  {} [label=\"{}\", shape={}];", id, label, shape));
        }
        for e in &self.edges {
            let from = node_id(&e.from_type, &e.from_id);
            let to = node_id(&e.to_type, &e.to_id);
            lines.push(format!(
                "  {} -> {} [label=\"{}\"];",
                from,
                to,
                e.edge_type.as_str()
            ));
        }
        lines.push("}".to_string());
        lines.join("\n")
    }

    /// Cytoscape.js-compatible JSON for UI.
    pub fn to_cytoscape_json(&self) -> serde_json::Value {
        let node_id = |ty: &NodeType, id: &str| format!("{}_{}", ty.as_str(), id.replace('-', "_"));
        let nodes: Vec<serde_json::Value> = self
            .nodes
            .iter()
            .map(|n| {
                let (id, label, node_type) = match n {
                    ProvenanceNode::DrsObject { id, name, .. } => (
                        node_id(&NodeType::DrsObject, id),
                        name.as_deref().unwrap_or(id).to_string(),
                        "drs_object",
                    ),
                    ProvenanceNode::WesRun {
                        id,
                        workflow_type,
                        workflow_url,
                        ..
                    } => (
                        node_id(&NodeType::WesRun, id),
                        workflow_type
                            .as_deref()
                            .or(workflow_url.as_deref())
                            .unwrap_or(id)
                            .to_string(),
                        "wes_run",
                    ),
                };
                serde_json::json!({
                    "data": { "id": id, "label": label, "type": node_type }
                })
            })
            .collect();
        let edges: Vec<serde_json::Value> = self
            .edges
            .iter()
            .map(|e| {
                let from = node_id(&e.from_type, &e.from_id);
                let to = node_id(&e.to_type, &e.to_id);
                serde_json::json!({
                    "data": { "id": e.id, "source": from, "target": to, "edge_type": e.edge_type.as_str() }
                })
            })
            .collect();
        serde_json::json!({ "nodes": nodes, "edges": edges })
    }
}
