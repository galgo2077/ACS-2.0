//! Capability resolution and process-local registration for an authenticated session scope.

use std::{
    collections::HashMap,
    fs,
    path::PathBuf,
    time::{Duration, Instant},
};

use sha2::{Digest, Sha256};

use crate::contracts::{
    error::{AcsResult, Diagnostic, ErrorKind},
    session::SessionScope,
};

const LOOKUP_TIMEOUT: Duration = Duration::from_secs(5);
const STAGING_TIMEOUT: Duration = Duration::from_secs(120);
const CHECK_TIMEOUT: Duration = Duration::from_secs(10);
const RUN_TIMEOUT: Duration = Duration::from_secs(30);
pub const MAX_ARTIFACT_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_OUTPUT_BYTES: usize = 1024 * 1024;

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct Capability(pub String);

#[derive(Debug, Eq, PartialEq)]
pub struct McpTool {
    pub server: String,
    pub tool: String,
}

#[derive(Debug, Eq, PartialEq)]
pub enum Resolution {
    Native(PathBuf),
    Mcp(McpTool),
    Registered,
}

/// Indexed, side-effect-free lookups into the supervisor's trusted local state.
/// Derive authorization from the current effective scope, including MCP enablement.
/// An unavailable/disabled entry is None only when no configured capability matches.
/// Return Authorization for a matching denied entry and an error for a broken entry.
pub trait LocalTools {
    fn native(&self, scope: &SessionScope, key: &Capability) -> AcsResult<Option<PathBuf>>;
    fn mcp(&self, scope: &SessionScope, key: &Capability) -> AcsResult<Option<McpTool>>;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Origin {
    CliHub,
    CliAnything,
}

/// The only effects eligible for automatic registration. Scratch is disposable and
/// private to each worker invocation. Both classes exclude credentials and project data.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Effect {
    ReadOnly,
    PrivateScratch,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Manifest {
    pub capability: Capability,
    pub origin: Origin,
    pub upstream: String,
    pub version: String,
    pub license: String,
    pub effect: Effect,
}

pub struct Artifact {
    pub manifest: Manifest,
    /// Exact bytes validated and later executed, including any bundled dependencies.
    pub bytes: Vec<u8>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ArgumentKind {
    Bool,
    Integer,
    Text,
}

pub enum Argument {
    Bool(bool),
    Integer(i64),
    Text(String),
}

impl Argument {
    fn matches(&self, kind: ArgumentKind) -> bool {
        match (self, kind) {
            (Self::Bool(_), ArgumentKind::Bool) | (Self::Integer(_), ArgumentKind::Integer) => true,
            (Self::Text(text), ArgumentKind::Text) => text.len() <= 4096 && !text.contains('\0'),
            _ => false,
        }
    }
}

/// Approval from trusted policy for one exact artifact and invocation schema.
pub struct Review {
    pub manifest: Manifest,
    pub sha256: [u8; 32],
    pub arguments: Vec<ArgumentKind>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Action {
    LookupHub,
    Acquire,
    Generate,
    Validate,
    Reuse,
    Execute,
    Revoke,
}

pub trait Policy {
    fn authorize(&self, scope: &SessionScope, key: &Capability, action: Action) -> AcsResult<()>;

    /// Look up an independently established digest and approval for the exact
    /// capability, upstream identity, version, license and effects. Keep approval
    /// data outside candidate control. Return Authorization if approval is missing.
    fn review(&self, scope: &SessionScope, manifest: &Manifest) -> AcsResult<Review>;
}

pub trait Hub {
    /// Use upstream CLI-Hub discovery only. Treat catalog records as data.
    /// Enforce the deadline. None means an actual catalog miss.
    fn lookup(&self, key: &Capability, deadline: Instant) -> AcsResult<Option<Manifest>>;
}

/// Trusted platform boundary. Each method must enforce its deadline and artifact or
/// output limits at the boundary, including terminating descendants on timeout.
/// Use real OS isolation before touching untrusted code: no inherited credentials,
/// home, project mounts, services or agent sockets. Validation and invocation must
/// run offline with a reviewed runtime and only the exact approved artifact mounted.
/// Acquisition may use narrowly authorized source access. Generation needs an
/// upstream skill and a separately authorized, isolated provider bridge.
/// Unsupported or failed isolation must error before any candidate action.
///
/// Arguments are data for the reviewed capability, never shell instructions. The
/// worker maps them to the reviewed upstream command or protocol. It must enforce
/// the effect class and must not unpack untrusted artifacts on the host.
pub trait IsolatedWorker {
    fn acquire(&self, offer: &Manifest, deadline: Instant) -> AcsResult<Vec<u8>>;
    fn generate(&self, key: &Capability, deadline: Instant) -> AcsResult<Artifact>;
    fn validate(&self, artifact: &Artifact, deadline: Instant) -> AcsResult<()>;
    fn run(
        &self,
        artifact: &Artifact,
        arguments: &[Argument],
        deadline: Instant,
    ) -> AcsResult<Vec<u8>>;
}

pub struct Resolver<'a> {
    local: &'a dyn LocalTools,
    policy: &'a dyn Policy,
    hub: &'a dyn Hub,
    worker: Option<&'a dyn IsolatedWorker>,
    registry: HashMap<(SessionScope, Capability), Artifact>,
}

impl<'a> Resolver<'a> {
    pub fn new(
        local: &'a dyn LocalTools,
        policy: &'a dyn Policy,
        hub: &'a dyn Hub,
        worker: Option<&'a dyn IsolatedWorker>,
    ) -> Self {
        Self {
            local,
            policy,
            hub,
            worker,
            registry: HashMap::new(),
        }
    }

    /// The supervisor supplies an authenticated scope and decides whether the
    /// capability is reusable. Only a true miss progresses to the next source.
    /// None is absent, Authorization is denied, and other errors are broken.
    pub fn resolve(
        &mut self,
        scope: &SessionScope,
        key: &Capability,
        reusable: bool,
    ) -> AcsResult<Option<Resolution>> {
        if let Some(path) = self.local.native(scope, key)? {
            if !path.is_absolute() {
                return Err(invalid("installed tool path must be absolute"));
            }
            let metadata = fs::metadata(&path).map_err(|error| {
                let kind = if error.kind() == std::io::ErrorKind::PermissionDenied {
                    ErrorKind::Authorization
                } else {
                    ErrorKind::Environment
                };
                diagnostic(kind, "installed tool path is inaccessible")
            })?;
            if !metadata.is_file() {
                return Err(invalid("installed tool path must name a regular file"));
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if metadata.permissions().mode() & 0o111 == 0 {
                    return Err(diagnostic(
                        ErrorKind::Authorization,
                        "installed tool lacks execute permission",
                    ));
                }
            }
            return Ok(Some(Resolution::Native(path)));
        }
        if let Some(tool) = self.local.mcp(scope, key)? {
            return Ok(Some(Resolution::Mcp(tool)));
        }

        let slot = (scope.clone(), key.clone());
        if let Some(artifact) = self.registry.get(&slot) {
            self.policy.authorize(scope, key, Action::Reuse)?;
            let review = self.review(scope, &artifact.manifest)?;
            verify(artifact, &review)?;
            return Ok(Some(Resolution::Registered));
        }

        self.policy.authorize(scope, key, Action::LookupHub)?;
        let artifact = match self.hub.lookup(key, Instant::now() + LOOKUP_TIMEOUT)? {
            Some(manifest) => {
                check_manifest(&manifest, key, Origin::CliHub)?;
                self.policy.authorize(scope, key, Action::Acquire)?;
                let review = self.review(scope, &manifest)?;
                let bytes = self
                    .worker()?
                    .acquire(&manifest, Instant::now() + STAGING_TIMEOUT)?;
                let artifact = Artifact { manifest, bytes };
                self.validate(scope, &artifact, &review)?;
                artifact
            }
            None if reusable => {
                self.policy.authorize(scope, key, Action::Generate)?;
                let artifact = self
                    .worker()?
                    .generate(key, Instant::now() + STAGING_TIMEOUT)?;
                check_manifest(&artifact.manifest, key, Origin::CliAnything)?;
                let review = self.review(scope, &artifact.manifest)?;
                self.validate(scope, &artifact, &review)?;
                artifact
            }
            None => return Ok(None),
        };

        self.registry.insert(slot, artifact);
        Ok(Some(Resolution::Registered))
    }

    pub fn execute_registered(
        &self,
        scope: &SessionScope,
        key: &Capability,
        arguments: &[Argument],
    ) -> AcsResult<Option<Vec<u8>>> {
        let Some(artifact) = self.registry.get(&(scope.clone(), key.clone())) else {
            return Ok(None);
        };

        self.policy.authorize(scope, key, Action::Execute)?;
        let review = self.review(scope, &artifact.manifest)?;
        verify(artifact, &review)?;
        if arguments.len() != review.arguments.len()
            || !arguments
                .iter()
                .zip(review.arguments)
                .all(|(value, kind)| value.matches(kind))
        {
            return Err(invalid("arguments do not match the approved schema"));
        }

        let output = self
            .worker()?
            .run(artifact, arguments, Instant::now() + RUN_TIMEOUT)?;
        if output.len() > MAX_OUTPUT_BYTES {
            return Err(invalid("worker output exceeded the byte limit"));
        }
        Ok(Some(output))
    }

    pub fn revoke(&mut self, scope: &SessionScope, key: &Capability) -> AcsResult<bool> {
        self.policy.authorize(scope, key, Action::Revoke)?;
        Ok(self
            .registry
            .remove(&(scope.clone(), key.clone()))
            .is_some())
    }

    fn worker(&self) -> AcsResult<&dyn IsolatedWorker> {
        self.worker
            .ok_or_else(|| diagnostic(ErrorKind::Environment, "isolated worker unavailable"))
    }

    fn review(&self, scope: &SessionScope, manifest: &Manifest) -> AcsResult<Review> {
        let review = self.policy.review(scope, manifest)?;
        if review.manifest != *manifest {
            return Err(invalid("review does not match the candidate manifest"));
        }
        Ok(review)
    }

    fn validate(
        &self,
        scope: &SessionScope,
        artifact: &Artifact,
        review: &Review,
    ) -> AcsResult<()> {
        verify(artifact, review)?;
        self.policy
            .authorize(scope, &artifact.manifest.capability, Action::Validate)?;
        self.worker()?
            .validate(artifact, Instant::now() + CHECK_TIMEOUT)
    }
}

fn check_manifest(manifest: &Manifest, key: &Capability, origin: Origin) -> AcsResult<()> {
    if manifest.capability != *key || manifest.origin != origin {
        return Err(invalid("candidate has the wrong capability or origin"));
    }

    if [&manifest.upstream, &manifest.version, &manifest.license]
        .iter()
        .any(|field| field.trim().is_empty())
    {
        return Err(invalid(
            "candidate requires upstream identity, version and license",
        ));
    }
    Ok(())
}

fn verify(artifact: &Artifact, review: &Review) -> AcsResult<()> {
    if artifact.bytes.is_empty() || artifact.bytes.len() > MAX_ARTIFACT_BYTES {
        return Err(invalid("candidate artifact size is invalid"));
    }

    let digest: [u8; 32] = Sha256::digest(&artifact.bytes).into();
    if digest != review.sha256 {
        return Err(invalid("candidate digest differs from the approved digest"));
    }
    Ok(())
}

fn invalid(message: &str) -> Diagnostic {
    diagnostic(ErrorKind::Contract, message)
}

fn diagnostic(kind: ErrorKind, message: &str) -> Diagnostic {
    Diagnostic {
        kind,
        operation: "tools".into(),
        location: None,
        message: message.into(),
        evidence: None,
    }
}

#[cfg(test)]
mod tests;
