#![cfg(unix)]

use std::{
    collections::BTreeMap,
    os::unix::{ffi::OsStringExt, fs::PermissionsExt},
    sync::{
        atomic::{AtomicBool, Ordering},
        Barrier,
    },
    time::{Duration, UNIX_EPOCH},
};

use reqwest::StatusCode;
use serde_json::{json, Value};

use super::*;
use crate::contracts::{
    error::SourceLocation,
    session::{
        AccountRef, EvidenceRef, ProfileDigest, ProjectId, ServerScope, SessionScope, ThreadId,
        UserScope, WorktreeId,
    },
};

#[derive(Default)]
struct Policy {
    opted_in: AtomicBool,
    revoked: AtomicBool,
}

impl MemoryAuthority for Policy {
    fn allows(&self, _: &SessionBinding, access: Access) -> bool {
        !self.revoked.load(Ordering::SeqCst)
            && (access != Access::ShareDecision || self.opted_in.load(Ordering::SeqCst))
    }

    fn sanitize_decision(
        &self,
        _: &SessionBinding,
        input: &ProjectDecision,
    ) -> AcsResult<ProjectDecision> {
        let mut decision = input.clone();
        decision.content = decision.content.split('|').next().unwrap().into();
        Ok(decision)
    }
}

#[derive(Default)]
struct Server {
    nodes: BTreeMap<String, Value>,
    calls: usize,
    offline: bool,
    commit_then_disconnect: bool,
    allow_anonymous: bool,
    extra_tools: bool,
    search_reply: Option<Value>,
}

struct Controlled(Arc<Mutex<Server>>);

impl mcp::Transport for Controlled {
    fn post(&mut self, request: &Value, authenticated: bool) -> AcsResult<mcp::Reply> {
        let mut server = self.0.lock().unwrap();
        server.calls += 1;
        if server.offline {
            return Err(unavailable());
        }
        let mut reply = mcp::Reply {
            status: StatusCode::OK,
            sse: true,
            body: Vec::new(),
        };
        if !authenticated && !server.allow_anonymous {
            assert_eq!(request["method"], "initialize");
            reply.status = StatusCode::UNAUTHORIZED;
            return Ok(reply);
        }
        let result = match request["method"].as_str().unwrap() {
            "initialize" => json!({
                "protocolVersion": "2025-11-25",
                "serverInfo": {"name": "mcp-memory"},
                "capabilities": {"tools": {}},
            }),
            "notifications/initialized" => {
                reply.status = StatusCode::ACCEPTED;
                return Ok(reply);
            }
            "tools/list" => {
                let mut tools = vec![
                    json!({"name": "create_entities"}),
                    json!({"name": "open_nodes"}),
                    json!({"name": "read_graph"}),
                    json!({"name": "search_nodes"}),
                ];
                if server.extra_tools {
                    tools.push(json!({"name": "code_index"}));
                }
                json!({"tools": tools})
            }
            "tools/call" => {
                let args = &request["params"]["arguments"];
                let output = match request["params"]["name"].as_str().unwrap() {
                    "create_entities" => {
                        let node = &args["entities"][0];
                        let name = node["name"].as_str().unwrap();
                        server
                            .nodes
                            .entry(name.into())
                            .or_insert_with(|| node.clone());
                        if std::mem::take(&mut server.commit_then_disconnect) {
                            return Err(unavailable());
                        }
                        json!([])
                    }
                    "open_nodes" => {
                        let name = args["names"][0].as_str().unwrap();
                        let found: Vec<_> = server.nodes.get(name).into_iter().collect();
                        json!({"entities": found, "relations": []})
                    }
                    "read_graph" | "search_nodes" => {
                        let query = args["query"].as_str().unwrap_or_default();
                        let limit = args["limit"].as_u64().unwrap() as usize;
                        let found: Vec<_> = server
                            .nodes
                            .values()
                            .filter(|node| {
                                node["entityType"] == args["entityType"]
                                    && node["observations"][0].as_str().unwrap().contains(query)
                            })
                            .take(limit)
                            .collect();
                        if request["params"]["name"] == "search_nodes" {
                            server.search_reply.clone().unwrap_or_else(|| json!(found))
                        } else {
                            json!({"entities": found, "relations": []})
                        }
                    }
                    _ => panic!("unexpected tool"),
                };
                json!({"content": [{"type": "text", "text": output.to_string()}]})
            }
            _ => panic!("unexpected method"),
        };
        let response = json!({"jsonrpc": "2.0", "id": request["id"], "result": result});
        reply.body = format!("data: {response}\n\n").into_bytes();
        Ok(reply)
    }
}

fn binding(tree: &str, thread: &str) -> SessionBinding {
    SessionBinding {
        scope: SessionScope {
            server: ServerScope {
                user_scope: UserScope("synthetic-user".into()),
                account_ref: AccountRef("account-a".into()),
                profile_digest: ProfileDigest("profile-a".into()),
            },
            project_id: ProjectId("project-a".into()),
            worktree_id: WorktreeId(tree.into()),
        },
        thread_id: ThreadId(thread.into()),
    }
}

fn scope(binding: &SessionBinding) -> ProjectScope {
    ProjectScope {
        user_scope: binding.scope.server.user_scope.clone(),
        account_ref: binding.scope.server.account_ref.clone(),
        project_id: binding.scope.project_id.clone(),
    }
}

fn note(binding: SessionBinding, revision: u64) -> WorkNote {
    WorkNote {
        binding,
        revision,
        last_ok: Some("synthetic private summary".into()),
        failure: Some(Diagnostic {
            kind: ErrorKind::Logic,
            operation: "synthetic".into(),
            location: Some(SourceLocation {
                path: std::ffi::OsString::from_vec(vec![b'x', 0xff]).into(),
                line: Some(42),
            }),
            message: "synthetic failure".into(),
            evidence: Some(EvidenceRef("local-evidence".into())),
        }),
        next: Some("synthetic next step".into()),
        evidence: None,
        timestamp: UNIX_EPOCH - Duration::from_nanos(3),
    }
}

fn notes_dir() -> tempfile::TempDir {
    tempfile::Builder::new()
        .permissions(std::fs::Permissions::from_mode(0o700))
        .tempdir()
        .unwrap()
}

fn decision(id: &str, content: &str) -> ProjectDecision {
    ProjectDecision {
        id: id.into(),
        content: content.into(),
        evidence: Some(EvidenceRef("private".into())),
    }
}

fn project(
    scope: ProjectScope,
    policy: Arc<Policy>,
    dir: &std::path::Path,
    server: Arc<Mutex<Server>>,
) -> Arc<ProjectMemory> {
    let backend = McpMemory::with_transport(scope.clone(), Box::new(Controlled(server)));
    let notes = Arc::new(PrivateNotes::open(dir).unwrap());
    ProjectMemory::new(scope, policy, notes, Some(backend)).unwrap()
}

#[test]
fn shares_sanitized_decisions_and_rechecks_live_authority_on_warm_reads() {
    let dir = notes_dir();
    let first = binding("tree-a", "thread-a");
    let second = binding("tree-b", "thread-b");
    let scope = scope(&first);
    let policy = Arc::new(Policy::default());
    let server = Arc::new(Mutex::new(Server::default()));
    let project = project(
        scope.clone(),
        Arc::clone(&policy),
        dir.path(),
        Arc::clone(&server),
    );
    let mut a = project.bind(first).unwrap();
    let b = project.bind(second).unwrap();
    let input = decision("one", "approved canary|private canary");
    assert_eq!(
        a.save_decision(&scope, &input).unwrap_err().kind,
        ErrorKind::Authorization
    );
    assert_eq!(server.lock().unwrap().calls, 0);
    policy.opted_in.store(true, Ordering::SeqCst);
    a.save_decision(&scope, &input).unwrap();
    let found = b.recall_decisions(&scope, "approved", 10).unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].content, "approved canary");
    assert!(found[0].evidence.is_none());
    assert!(b
        .recall_decisions(&scope, "private canary", 10)
        .unwrap()
        .is_empty());
    let _ = b.recall_decisions(&scope, "approved", 10).unwrap();
    let calls = server.lock().unwrap().calls;
    assert_eq!(a.recall_decisions(&scope, "approved", 10).unwrap(), found);
    assert_eq!(server.lock().unwrap().calls, calls);
    policy.revoked.store(true, Ordering::SeqCst);
    assert_eq!(
        b.recall_decisions(&scope, "approved", 10).unwrap_err().kind,
        ErrorKind::Authorization
    );
    assert_eq!(server.lock().unwrap().calls, calls);
    policy.revoked.store(false, Ordering::SeqCst);
    a.save_decision(&scope, &decision("two", "approved update"))
        .unwrap();
    assert_eq!(b.recall_decisions(&scope, "approved", 10).unwrap().len(), 2);
    a.save_decision(&scope, &input).unwrap();
    assert_eq!(
        a.save_decision(&scope, &decision("one", "approved conflict"))
            .unwrap_err()
            .kind,
        ErrorKind::Logic
    );
}

#[test]
fn denies_wrong_boundary_before_transport_and_isolates_backends() {
    let dir = notes_dir();
    let first = binding("tree-a", "thread-a");
    let home = scope(&first);
    let policy = Arc::new(Policy::default());
    policy.opted_in.store(true, Ordering::SeqCst);
    let home_server = Arc::new(Mutex::new(Server::default()));
    let home_project = project(
        home.clone(),
        Arc::clone(&policy),
        dir.path(),
        Arc::clone(&home_server),
    );
    let mut a = home_project.bind(first.clone()).unwrap();
    for changed in [
        SessionBinding {
            scope: SessionScope {
                project_id: ProjectId("project-b".into()),
                ..first.scope.clone()
            },
            ..first.clone()
        },
        SessionBinding {
            scope: SessionScope {
                server: ServerScope {
                    account_ref: AccountRef("account-b".into()),
                    ..first.scope.server.clone()
                },
                ..first.scope.clone()
            },
            ..first.clone()
        },
        SessionBinding {
            scope: SessionScope {
                server: ServerScope {
                    user_scope: UserScope("user-b".into()),
                    ..first.scope.server.clone()
                },
                ..first.scope.clone()
            },
            ..first.clone()
        },
    ] {
        let other = scope(&changed);
        let canary = decision("canary", "scoped canary");
        assert!(home_project.bind(changed.clone()).is_err());
        assert_eq!(
            a.recall_decisions(&other, "canary", 0).unwrap_err().kind,
            ErrorKind::Authorization
        );
        assert_eq!(
            a.save_decision(&other, &canary).unwrap_err().kind,
            ErrorKind::Authorization
        );
        assert_eq!(home_server.lock().unwrap().calls, 0);
        let other_project = project(
            other.clone(),
            Arc::clone(&policy),
            dir.path(),
            Default::default(),
        );
        let mut other_session = other_project.bind(changed).unwrap();
        other_session.save_decision(&other, &canary).unwrap();
        assert_eq!(
            other_session
                .recall_decisions(&other, "canary", 10)
                .unwrap()
                .len(),
            1
        );
    }
    assert!(a.recall_decisions(&home, "canary", 10).unwrap().is_empty());
}

#[test]
fn isolates_full_private_binding_and_recovers_after_outage() {
    let dir = notes_dir();
    let first = binding("tree-a", "thread-a");
    let scope = scope(&first);
    let policy = Arc::new(Policy::default());
    policy.opted_in.store(true, Ordering::SeqCst);
    let server = Arc::new(Mutex::new(Server {
        offline: true,
        ..Server::default()
    }));
    let make_project = || {
        project(
            scope.clone(),
            Arc::clone(&policy),
            dir.path(),
            Arc::clone(&server),
        )
    };
    let project = make_project();
    let mut a = project.bind(first.clone()).unwrap();
    let initial = note(first.clone(), u64::MAX - 1);
    a.save_note(&initial).unwrap();
    for other in [
        binding("tree-b", "thread-a"),
        binding("tree-a", "thread-b"),
        {
            let mut other = first.clone();
            other.scope.server.profile_digest = ProfileDigest("profile-b".into());
            other
        },
    ] {
        let mut b = project.bind(other.clone()).unwrap();
        assert_eq!(
            b.load_note(&first).unwrap_err().kind,
            ErrorKind::Authorization
        );
        assert_eq!(
            b.save_note(&initial).unwrap_err().kind,
            ErrorKind::Authorization
        );
        assert_eq!(b.load_note(&other).unwrap(), None);
    }
    assert_eq!(
        a.recall_decisions(&scope, "", 5).unwrap_err().kind,
        ErrorKind::Transport
    );
    let shared = decision("outage", "recovered synthetic decision");
    assert_eq!(
        a.save_decision(&scope, &shared).unwrap_err().kind,
        ErrorKind::Transport
    );
    assert!(server.lock().unwrap().nodes.is_empty());
    assert_eq!(
        a.save_note(&initial).unwrap_err().message,
        "stale private note revision"
    );
    drop(a);
    drop(project);
    let mut a = make_project().bind(first.clone()).unwrap();
    assert_eq!(a.load_note(&first).unwrap(), Some(initial));
    {
        let mut server = server.lock().unwrap();
        server.offline = false;
        server.commit_then_disconnect = true;
    }
    assert!(a.recall_decisions(&scope, "", 5).unwrap().is_empty());
    assert_eq!(
        a.save_decision(&scope, &shared).unwrap_err().kind,
        ErrorKind::UncertainEffect
    );
    assert_eq!(a.recall_decisions(&scope, "", 5).unwrap().len(), 1);
    a.save_decision(&scope, &shared).unwrap();
    assert_eq!(server.lock().unwrap().nodes.len(), 1);
    let mut too_big = note(first.clone(), u64::MAX);
    too_big.next = Some("x".repeat(8193));
    assert_eq!(a.save_note(&too_big).unwrap_err().kind, ErrorKind::Contract);
    a.save_note(&note(first.clone(), u64::MAX)).unwrap();
    assert_eq!(a.load_note(&first).unwrap().unwrap().revision, u64::MAX);
}

#[test]
fn concurrent_connections_reject_the_same_revision_atomically() {
    let dir = notes_dir();
    let binding = binding("tree-a", "thread-a");
    let scope = scope(&binding);
    let make_project = || {
        ProjectMemory::new(
            scope.clone(),
            Arc::new(Policy::default()),
            Arc::new(PrivateNotes::open(dir.path()).unwrap()),
            None,
        )
        .unwrap()
    };
    let a = make_project().bind(binding.clone()).unwrap();
    let b = make_project().bind(binding.clone()).unwrap();
    let barrier = Barrier::new(2);
    let results = std::thread::scope(|threads| {
        let handles = [a, b].map(|mut handle| {
            let binding = &binding;
            let barrier = &barrier;
            threads.spawn(move || {
                barrier.wait();
                handle.save_note(&note(binding.clone(), 5))
            })
        });
        handles.map(|handle| handle.join().unwrap())
    });
    assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
    assert_eq!(
        results.into_iter().find_map(Result::err).unwrap().message,
        "stale private note revision"
    );
}

#[test]
fn rejects_open_or_overexposed_services_and_untrusted_note_paths() {
    let dir = notes_dir();
    let first = binding("tree-a", "thread-a");
    let scope = scope(&first);
    let server = Arc::new(Mutex::new(Server {
        allow_anonymous: true,
        ..Server::default()
    }));
    let project = project(
        scope.clone(),
        Default::default(),
        dir.path(),
        Arc::clone(&server),
    );
    let a = project.bind(first).unwrap();
    assert_eq!(
        a.recall_decisions(&scope, "canary", 3).unwrap_err().kind,
        ErrorKind::Authorization
    );
    assert_eq!(server.lock().unwrap().calls, 1);
    {
        let mut state = server.lock().unwrap();
        state.allow_anonymous = false;
        state.extra_tools = true;
    }
    assert_eq!(
        a.recall_decisions(&scope, "canary", 3).unwrap_err().kind,
        ErrorKind::Authorization
    );
    assert_eq!(server.lock().unwrap().calls, 5);
    assert!(McpMemory::local_https(
        scope,
        "192.0.2.1:8443".parse().unwrap(),
        b"fixture",
        &"x".repeat(48)
    )
    .is_err());
    let dir_link = dir.path().join("linked");
    std::os::unix::fs::symlink(dir.path(), &dir_link).unwrap();
    assert!(PrivateNotes::open(&dir_link).is_err());
}

#[test]
fn search_requires_an_array_of_authorized_nodes() {
    let route = scope(&binding("tree-a", "thread-a"));
    let server = Arc::new(Mutex::new(Server::default()));
    let mut backend = McpMemory::with_transport(route, Box::new(Controlled(server.clone())));
    assert!(backend.search("missing", 1).unwrap().is_empty());
    for malformed in [json!({"entities": []}), json!([{"name": "incomplete"}])] {
        server.lock().unwrap().search_reply = Some(malformed);
        assert_eq!(
            backend.search("test", 1).unwrap_err().kind,
            ErrorKind::Contract
        );
    }
    server.lock().unwrap().search_reply = Some(json!([{
        "name": "test", "entityType": "foreign", "observations": ["test"]
    }]));
    assert_eq!(
        backend.search("test", 1).unwrap_err().kind,
        ErrorKind::Authorization
    );
}
