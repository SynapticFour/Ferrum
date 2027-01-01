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
    /// One upload (P2): who sent which object, when, over which channel.
    Ingest,
}

impl NodeType {
    pub fn as_str(&self) -> &'static str {
        match self {
            NodeType::DrsObject => "drs_object",
            NodeType::WesRun => "wes_run",
            NodeType::Ingest => "ingest",
        }
    }
}

impl std::str::FromStr for NodeType {
    type Err = std::convert::Infallible;
    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        Ok(match s {
            "wes_run" => NodeType::WesRun,
            "ingest" => NodeType::Ingest,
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
    /// An upload brought an object into this node (ingest → drs_object).
    Ingested,
}

impl EdgeType {
    pub fn as_str(&self) -> &'static str {
        match self {
            EdgeType::Input => "input",
            EdgeType::Output => "output",
            EdgeType::DerivedFrom => "derived_from",
            EdgeType::Ingested => "ingested",
        }
    }
}

impl std::str::FromStr for EdgeType {
    type Err = std::convert::Infallible;
    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        Ok(match s {
            "output" => EdgeType::Output,
            "derived_from" => EdgeType::DerivedFrom,
            "ingested" => EdgeType::Ingested,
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
    /// One upload (P2); the fields of [`IngestRecord`].
    Ingest(IngestRecord),
}

/// How an object came into this node (P2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum IngestChannel {
    /// Multipart upload over the API (`/api/v1/drs/ingest/file`).
    Api,
    /// The same upload, sent by a web interface that says so (`channel=ui`).
    Ui,
    /// Resumable upload in chunks.
    ApiChunked,
    /// Nanopore run (`/api/v1/ingest/ont`).
    Ont,
    /// An object pushed from an edge node (`already_encrypted`, ADR-041).
    EdgeSync,
    /// An object from a sneakernet bundle (`/api/v1/sync/import`).
    UsbImport,
    /// A file already on this node's storage, registered by path.
    PathImport,
    /// External storage or a URL registered without its bytes passing through Ferrum.
    UrlRegister,
    /// Object metadata created over the API without bytes.
    ApiRegister,
}

impl IngestChannel {
    pub fn as_str(&self) -> &'static str {
        match self {
            IngestChannel::Api => "api",
            IngestChannel::Ui => "ui",
            IngestChannel::ApiChunked => "api_chunked",
            IngestChannel::Ont => "ont",
            IngestChannel::EdgeSync => "edge_sync",
            IngestChannel::UsbImport => "usb_import",
            IngestChannel::PathImport => "path_import",
            IngestChannel::UrlRegister => "url_register",
            IngestChannel::ApiRegister => "api_register",
        }
    }
}

/// One upload, as recorded in the provenance graph (P2) and kept as the edge's metadata.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct IngestRecord {
    /// Id of the ingest node.
    pub id: String,
    pub channel: IngestChannel,
    /// Subject of the token that sent it (`None` = anonymous upload, where allowed).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team: Option<String>,
    /// RFC 3339 UTC.
    pub at: String,
    /// Node an edge sync or a sneakernet bundle came from, when it says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
    /// File name as sent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_name: Option<String>,
    /// Where the sample came from, as the uploader stated it (`sample_origin`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sample_origin: Option<serde_json::Value>,
}

impl IngestRecord {
    pub fn new(channel: IngestChannel, by: Option<String>, team: Option<String>) -> Self {
        Self {
            id: ulid::Ulid::new().to_string(),
            channel,
            by,
            team,
            at: crate::timefmt::WireTime::wire_rfc3339(&time::OffsetDateTime::now_utc()),
            origin: None,
            source_name: None,
            sample_origin: None,
        }
    }

    fn label(&self) -> String {
        match self.by.as_deref() {
            Some(by) => format!("{} by {}", self.channel.as_str(), by),
            None => format!("{} upload", self.channel.as_str()),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ProvenanceGraph {
    pub nodes: Vec<ProvenanceNode>,
    pub edges: Vec<ProvenanceEdge>,
}

impl ProvenanceGraph {
    /// Remove who uploaded (subject, team) and the sample origin from ingest nodes, unless
    /// `is_admin` or the viewer is the uploader (P2). Channel, time, file name and origin
    /// node stay: they say how data arrived without naming a person.
    pub fn redact_people(&mut self, viewer: Option<&str>, is_admin: bool) {
        if is_admin {
            return;
        }
        for n in &mut self.nodes {
            if let ProvenanceNode::Ingest(r) = n {
                if viewer.is_some() && r.by.as_deref() == viewer {
                    continue;
                }
                r.by = None;
                r.team = None;
                r.sample_origin = None;
            }
        }
    }

    /// Ids of the objects in this graph.
    pub fn object_ids(&self) -> Vec<String> {
        self.nodes
            .iter()
            .filter_map(|n| match n {
                ProvenanceNode::DrsObject { id, .. } => Some(id.clone()),
                _ => None,
            })
            .collect()
    }

    /// Take out objects the viewer may not see, with their edges and the uploads that lead
    /// only to them: a graph names files, and an upload its original file name.
    pub fn remove_objects(&mut self, hidden: &std::collections::HashSet<String>) {
        if hidden.is_empty() {
            return;
        }
        let gone = |ty: &NodeType, id: &String| *ty == NodeType::DrsObject && hidden.contains(id);
        self.edges
            .retain(|e| !gone(&e.from_type, &e.from_id) && !gone(&e.to_type, &e.to_id));
        let linked: std::collections::HashSet<String> = self
            .edges
            .iter()
            .flat_map(|e| [e.from_id.clone(), e.to_id.clone()])
            .collect();
        self.nodes.retain(|n| match n {
            ProvenanceNode::DrsObject { id, .. } => !hidden.contains(id),
            ProvenanceNode::Ingest(r) => linked.contains(&r.id),
            ProvenanceNode::WesRun { .. } => true,
        });
    }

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
                ProvenanceNode::Ingest(r) => (
                    node_id(&NodeType::Ingest, &r.id),
                    r.label().replace('"', "'"),
                ),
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
                ProvenanceNode::Ingest(r) => (
                    node_id(&NodeType::Ingest, &r.id),
                    r.label().replace('"', "\\\""),
                    "note",
                ),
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
                    ProvenanceNode::Ingest(r) => {
                        (node_id(&NodeType::Ingest, &r.id), r.label(), "ingest")
                    }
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
