//! Offline lookup over both registries from one verified upstream CLI-Hub revision.
use super::error;
use crate::{
    contracts::error::{AcsResult, ErrorKind},
    tools::{Capability, Hub, Manifest, Origin},
};
use serde::Deserialize;
use serde_json::Value;
use std::{collections::HashMap, time::Instant};

#[derive(Deserialize)]
struct Registry {
    clis: Vec<Value>,
}

/// A broker approval associates an exact catalog record with its independently
/// reviewed immutable candidate. Catalog installation strings are inert data.
pub struct CatalogApproval {
    pub record: Value,
    pub manifest: Manifest,
}

pub struct CliHubCatalog {
    records: HashMap<String, Vec<Value>>,
    approvals: Vec<CatalogApproval>,
    expires: Instant,
}

impl CliHubCatalog {
    pub fn from_snapshot(
        harness: &[u8],
        public: &[u8],
        approvals: Vec<CatalogApproval>,
        expires: Instant,
    ) -> AcsResult<Self> {
        let invalid = || error(ErrorKind::Contract, "invalid CLI-Hub registry snapshot");
        let mut records = HashMap::<String, Vec<Value>>::new();
        for bytes in [harness, public] {
            if bytes.len() > 16 * 1024 * 1024 {
                return Err(invalid());
            }
            let registry: Registry = serde_json::from_slice(bytes).map_err(|_| invalid())?;
            for entry in registry.clis {
                let name = entry["name"]
                    .as_str()
                    .filter(|v| !v.is_empty())
                    .ok_or_else(invalid)?;
                records
                    .entry(name.to_ascii_lowercase())
                    .or_default()
                    .push(entry);
            }
        }
        Ok(Self {
            records,
            approvals,
            expires,
        })
    }
}
impl Hub for CliHubCatalog {
    fn lookup(&self, key: &Capability, deadline: Instant) -> AcsResult<Option<Manifest>> {
        if Instant::now() >= deadline.min(self.expires) {
            return Err(error(ErrorKind::Environment, "CLI-Hub snapshot expired"));
        }
        let Some(records) = self.records.get(&key.0.to_ascii_lowercase()) else {
            return Ok(None);
        };
        let mut grants = self.approvals.iter().filter(|p| {
            &p.manifest.capability == key
                && p.manifest.origin == Origin::CliHub
                && records.contains(&p.record)
        });
        let grant = grants
            .next()
            .ok_or_else(|| error(ErrorKind::Authorization, "catalog entry has no approval"))?;
        if grants.next().is_some() {
            return Err(error(ErrorKind::Contract, "ambiguous catalog approval"));
        }
        Ok(Some(grant.manifest.clone()))
    }
}
