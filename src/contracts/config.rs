//! Typed schema for authoring data in the repository's acs.nix.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Settings {
    pub schema_version: u32,
    pub resume: ResumeSettings,
    pub context: ContextSettings,
}

pub const SCHEMA_VERSION: u32 = 1;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ResumeSettings {
    pub auto_recover: bool,
    pub system_wake: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ContextSettings {
    pub hot_summary_bytes: usize,
}
