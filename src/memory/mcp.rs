use std::{io::Read, net::SocketAddr, time::Duration};

use reqwest::{
    blocking::Client,
    header::{HeaderValue, ACCEPT, AUTHORIZATION, CONTENT_TYPE},
    redirect::Policy,
    StatusCode,
};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::contracts::{
    error::{AcsResult, ErrorKind},
    memory::{ProjectDecision, ProjectScope},
};

use super::{denied, entity_type, failure, unavailable, valid_decision};

const VERSION: &str = "2025-11-25";
const MAX_REPLY: u64 = 1024 * 1024;
const USED_TOOLS: &[&str] = &[
    "create_entities",
    "open_nodes",
    "read_graph",
    "search_nodes",
];
const OTHER_GRAPH_TOOLS: &[&str] = &[
    "create_relations",
    "add_observations",
    "delete_entities",
    "delete_observations",
    "delete_relations",
    "get_entity",
    "graph_stats",
    "search_relations",
    "find_path",
    "compact",
    "get_neighbors",
    "describe_entity",
    "list_entity_types",
    "list_relation_types",
    "upsert_entities",
    "export_graph",
    "merge_entities",
    "extract_subgraph",
    "batch_get_entities",
    "find_all_paths",
    "entity_exists",
    "degree",
];

/// Connection to a broker-provisioned instance of the unmodified upstream
/// server. Use separate credentials, TLS trust and persistent storage for each
/// boundary. The broker must keep the raw endpoint out of session tool lists.
pub struct McpMemory {
    scope: ProjectScope,
    entity_type: String,
    ready: bool,
    transport: Box<dyn Transport>,
}

impl McpMemory {
    /// Trust only the supplied per-boundary CA. Use an IP SAN for the literal
    /// loopback address. This constructor performs no I/O to the endpoint.
    pub fn local_https(
        scope: ProjectScope,
        address: SocketAddr,
        ca_pem: &[u8],
        token: &str,
    ) -> AcsResult<Self> {
        if !address.ip().is_loopback()
            || address.port() == 0
            || token.len() < 32
            || token.bytes().any(|byte| !byte.is_ascii_graphic())
        {
            return Err(denied());
        }
        let mut authorization =
            HeaderValue::from_str(&format!("Bearer {token}")).map_err(|_| denied())?;
        authorization.set_sensitive(true);
        let ca = reqwest::Certificate::from_pem(ca_pem)
            .map_err(|_| failure(ErrorKind::Contract, "invalid memory service CA"))?;
        let client = Client::builder()
            .use_rustls_tls()
            .tls_built_in_root_certs(false)
            .add_root_certificate(ca)
            .https_only(true)
            .no_proxy()
            .redirect(Policy::none())
            .retry(reqwest::retry::never())
            .connect_timeout(Duration::from_secs(2))
            .timeout(Duration::from_secs(5))
            .build()
            .map_err(|_| unavailable())?;

        Ok(Self::with_transport(
            scope,
            Box::new(Https {
                client,
                endpoint: format!("https://{address}/mcp"),
                authorization,
            }),
        ))
    }

    pub(super) fn with_transport(scope: ProjectScope, transport: Box<dyn Transport>) -> Self {
        Self {
            entity_type: entity_type(&scope),
            scope,
            ready: false,
            transport,
        }
    }

    pub(super) fn scope(&self) -> &ProjectScope {
        &self.scope
    }

    pub(super) fn search(&mut self, query: &str, limit: usize) -> AcsResult<Vec<ProjectDecision>> {
        let mut args = json!({"entityType": self.entity_type, "limit": limit});
        let nodes = if query.is_empty() {
            parse_graph(tool_content(self.tool("read_graph", args, false)?)?)?
        } else {
            args["query"] = json!(query);
            let content = tool_content(self.tool("search_nodes", args, false)?)?;
            serde_json::from_value::<Vec<Node>>(content).map_err(|_| protocol_error())?
        };
        nodes
            .into_iter()
            .take(limit)
            .map(|node| self.decision(node))
            .collect()
    }

    pub(super) fn save(&mut self, decision: &ProjectDecision) -> AcsResult<()> {
        // create_entities preserves an existing name. A single read-back
        // distinguishes an idempotent reassertion from a conflicting ID.
        self.tool(
            "create_entities",
            json!({"entities": [{
                "name": decision.id,
                "entityType": self.entity_type,
                "observations": [decision.content],
            }]}),
            true,
        )?;

        let graph = self
            .tool("open_nodes", json!({"names": [decision.id]}), false)
            .and_then(tool_content)
            .and_then(parse_graph)
            .map_err(|_| uncertain())?;
        let [node]: [Node; 1] = graph.try_into().map_err(|_| uncertain())?;
        let stored = self.decision(node).map_err(|_| uncertain())?;
        if stored.id != decision.id {
            return Err(uncertain());
        }
        if stored.content != decision.content {
            return Err(failure(
                ErrorKind::Logic,
                "project decision ID already exists",
            ));
        }
        Ok(())
    }

    fn decision(&self, node: Node) -> AcsResult<ProjectDecision> {
        if node.entity_type != self.entity_type {
            return Err(denied());
        }
        let [content]: [String; 1] = node.observations.try_into().map_err(|_| protocol_error())?;
        let decision = ProjectDecision {
            id: node.name,
            content,
            evidence: None,
        };
        if !valid_decision(&decision) {
            return Err(protocol_error());
        }
        Ok(decision)
    }

    fn initialize(&mut self) -> AcsResult<()> {
        // The upstream HTTP service may be configured without auth. Prove that
        // this endpoint rejects an unauthenticated request before sending data.
        let initialize = json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": {
                "protocolVersion": VERSION, "capabilities": {},
                "clientInfo": {"name": "acs-memory", "version": "1"},
            },
        });
        let probe = self.transport.post(&initialize, false)?;
        if probe.status != StatusCode::UNAUTHORIZED {
            return Err(denied());
        }
        let response = rpc_result(self.transport.post(&initialize, true)?, 1)?;
        if response["protocolVersion"] != VERSION
            || response["serverInfo"]["name"] != "mcp-memory"
            || !response["capabilities"]["tools"].is_object()
        {
            return Err(protocol_error());
        }
        let ack = self.transport.post(
            &json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
            true,
        )?;
        if ack.status != StatusCode::ACCEPTED {
            return Err(protocol_error());
        }
        let tools = rpc_result(
            self.transport.post(
                &json!({"jsonrpc": "2.0", "id": 3, "method": "tools/list"}),
                true,
            )?,
            3,
        )?;
        let advertised = tools["tools"].as_array().ok_or_else(protocol_error)?;
        let names: Vec<_> = advertised
            .iter()
            .map(|tool| tool["name"].as_str().ok_or_else(protocol_error))
            .collect::<AcsResult<_>>()?;
        if tools.get("nextCursor").is_some()
            || names
                .iter()
                .any(|name| !USED_TOOLS.contains(name) && !OTHER_GRAPH_TOOLS.contains(name))
            || USED_TOOLS.iter().any(|name| !names.contains(name))
        {
            return Err(failure(
                ErrorKind::Authorization,
                "memory service tool set rejected",
            ));
        }
        self.ready = true;
        Ok(())
    }

    fn tool(&mut self, name: &str, args: Value, writes: bool) -> AcsResult<Value> {
        if !self.ready {
            self.initialize()?;
        }
        let reply = self
            .transport
            .post(
                &json!({
                    "jsonrpc": "2.0", "id": 2, "method": "tools/call",
                    "params": {"name": name, "arguments": args},
                }),
                true,
            )
            .and_then(|reply| rpc_result(reply, 2))
            .and_then(|result| {
                if !result.is_object() || result.get("isError").is_some_and(|flag| flag != false) {
                    return Err(protocol_error());
                }
                Ok(result)
            });
        reply.map_err(|error| {
            self.ready = false;
            if writes && error.kind != ErrorKind::Authorization {
                uncertain()
            } else {
                error
            }
        })
    }
}

#[derive(Deserialize)]
struct Node {
    name: String,
    #[serde(rename = "entityType")]
    entity_type: String,
    observations: Vec<String>,
}

fn parse_graph(graph: Value) -> AcsResult<Vec<Node>> {
    #[derive(Deserialize)]
    struct Graph {
        entities: Vec<Node>,
    }
    serde_json::from_value::<Graph>(graph)
        .map(|graph| graph.entities)
        .map_err(|_| protocol_error())
}

fn rpc_result(reply: Reply, id: u64) -> AcsResult<Value> {
    match reply.status {
        StatusCode::OK => {}
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => return Err(denied()),
        status if status.is_server_error() => return Err(unavailable()),
        _ => return Err(protocol_error()),
    }
    let body = if reply.sse {
        // Upstream sends one event and closes the POST stream.
        let text = std::str::from_utf8(&reply.body).map_err(|_| protocol_error())?;
        let mut data = text.lines().filter_map(|line| line.strip_prefix("data:"));
        let first = data.next().ok_or_else(protocol_error)?;
        if data.next().is_some() {
            return Err(protocol_error());
        }
        first.trim_start().as_bytes()
    } else {
        &reply.body
    };
    let mut message: Value = serde_json::from_slice(body).map_err(|_| protocol_error())?;
    if message["jsonrpc"] != "2.0" || message["id"] != id || message.get("error").is_some() {
        return Err(protocol_error());
    }
    message
        .as_object_mut()
        .and_then(|msg| msg.remove("result"))
        .ok_or_else(protocol_error)
}

fn tool_content(mut result: Value) -> AcsResult<Value> {
    if let Some(content) = result
        .as_object_mut()
        .and_then(|result| result.remove("structuredContent"))
    {
        return Ok(content);
    }
    let content = result["content"].as_array().ok_or_else(protocol_error)?;
    let [part] = content.as_slice() else {
        return Err(protocol_error());
    };
    if part["type"] != "text" {
        return Err(protocol_error());
    }
    let text = part["text"].as_str().ok_or_else(protocol_error)?;
    serde_json::from_str(text).map_err(|_| protocol_error())
}

fn protocol_error() -> crate::contracts::error::Diagnostic {
    failure(
        ErrorKind::Contract,
        "incompatible or rejected memory service response",
    )
}

fn uncertain() -> crate::contracts::error::Diagnostic {
    failure(
        ErrorKind::UncertainEffect,
        "project decision write could not be verified",
    )
}

pub(super) struct Reply {
    pub status: StatusCode,
    pub sse: bool,
    pub body: Vec<u8>,
}

pub(super) trait Transport: Send {
    fn post(&mut self, request: &Value, authenticated: bool) -> AcsResult<Reply>;
}

struct Https {
    client: Client,
    endpoint: String,
    authorization: HeaderValue,
}

impl Transport for Https {
    fn post(&mut self, body: &Value, authenticated: bool) -> AcsResult<Reply> {
        let mut request = self
            .client
            .post(&self.endpoint)
            .header(ACCEPT, "application/json, text/event-stream")
            .header("MCP-Protocol-Version", VERSION)
            .json(body);
        if authenticated {
            request = request.header(AUTHORIZATION, self.authorization.clone());
        }
        let response = request.send().map_err(|_| unavailable())?;
        let status = response.status();
        let kind = response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.split(';').next())
            .unwrap_or_default();
        let sse = kind == "text/event-stream";
        let mut body = Vec::new();
        if status == StatusCode::OK {
            if !sse && kind != "application/json" {
                return Err(protocol_error());
            }
            response
                .take(MAX_REPLY + 1)
                .read_to_end(&mut body)
                .map_err(|_| unavailable())?;
            if body.len() as u64 > MAX_REPLY {
                return Err(protocol_error());
            }
        }
        Ok(Reply { status, sse, body })
    }
}
