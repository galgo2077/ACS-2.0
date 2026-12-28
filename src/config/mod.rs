//! Portable settings. Only the release export step needs Nix.
use crate::contracts::config::{ContextSettings, ResumeSettings, Settings, SCHEMA_VERSION};
use serde::de::{value::MapAccessDeserializer, MapAccess, Visitor};
use serde::{Deserialize, Deserializer};
use std::num::NonZeroUsize;
use std::{fmt, marker::PhantomData};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Document {
    schema_version: u32,
    #[serde(deserialize_with = "object")]
    resume: Resume,
    #[serde(deserialize_with = "object")]
    context: Context,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Resume {
    auto_recover: bool,
    system_wake: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Context {
    hot_summary_bytes: NonZeroUsize,
}

// Derived structs also accept positional arrays. Require named JSON keys at every level.
fn object<'de, D: Deserializer<'de>, T: Deserialize<'de>>(de: D) -> Result<T, D::Error> {
    struct Object<T>(PhantomData<T>);

    impl<'de, T: Deserialize<'de>> Visitor<'de> for Object<T> {
        type Value = T;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("a settings object")
        }

        fn visit_map<M: MapAccess<'de>>(self, map: M) -> Result<T, M::Error> {
            T::deserialize(MapAccessDeserializer::new(map))
        }
    }

    de.deserialize_map(Object(PhantomData))
}

fn decode(data: &[u8]) -> Result<Settings, serde_json::Error> {
    let mut de = serde_json::Deserializer::from_slice(data);
    let doc: Document = object(&mut de)?;
    de.end()?;
    if doc.schema_version != SCHEMA_VERSION {
        return Err(serde::de::Error::custom(format!(
            "unsupported schemaVersion {}, expected {SCHEMA_VERSION}",
            doc.schema_version
        )));
    }
    Ok(Settings {
        schema_version: doc.schema_version,
        resume: ResumeSettings {
            auto_recover: doc.resume.auto_recover,
            system_wake: doc.resume.system_wake,
        },
        context: ContextSettings {
            hot_summary_bytes: doc.context.hot_summary_bytes.get(),
        },
    })
}

/// Load the packaged release data without consulting the filesystem or environment.
pub fn defaults() -> Result<Settings, serde_json::Error> {
    decode(include_bytes!("defaults-v1.json"))
}

/// The caller supplies a complete JSON document from an explicitly selected user source.
/// Any decoding or validation failure leaves the current settings untouched.
pub fn apply_override(current: &mut Settings, data: &[u8]) -> Result<(), serde_json::Error> {
    let candidate = decode(data)?;
    *current = candidate;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_schema_one() {
        let settings = defaults().unwrap();
        assert_eq!(settings.schema_version, 1);
        assert!(settings.resume.auto_recover);
        assert!(!settings.resume.system_wake);
        assert_eq!(settings.context.hot_summary_bytes, 1024);
    }

    #[test]
    fn rejection_preserves_last_accepted_override() {
        let mut settings = defaults().unwrap();
        let valid = r#"{"schemaVersion":1,"resume":{"autoRecover":false,"systemWake":true},"context":{"hotSummaryBytes":256}}"#;
        apply_override(&mut settings, valid.as_bytes()).unwrap();
        assert!(!settings.resume.auto_recover);
        assert!(settings.resume.system_wake);
        assert_eq!(settings.context.hot_summary_bytes, 256);
        let accepted = settings.clone();

        let base = include_str!("defaults-v1.json");
        for invalid in [
            base.replace("\"schemaVersion\":1", "\"schemaVersion\":2"),
            base.replace("1024", "0"),
            base.replace("1024", "-1"),
            base.replace("1024", "1.5"),
            base.replace("1024", "18446744073709551616"),
            base.replace("true", "\"true\""),
            base.replace("systemWake", "system_wake"),
            base.replace(
                "\"systemWake\":false",
                "\"systemWake\":false,\"systemWake\":true",
            ),
            base.replace("\"autoRecover\":true,", ""),
            base.replace("\"context\"", "\"extra\":1,\"context\""),
            base.replace("\"autoRecover\"", "\"extra\":1,\"autoRecover\""),
            base.replace("\"hotSummaryBytes\"", "\"extra\":1,\"hotSummaryBytes\""),
            format!("{base}{{}}"),
            "[1,[true,false],[1024]]".into(),
            base.replace(r#"{"hotSummaryBytes":1024}"#, "[1024]"),
            base.replace(r#"{"autoRecover":true,"systemWake":false}"#, "[true,false]"),
            String::new(),
        ] {
            assert!(
                apply_override(&mut settings, invalid.as_bytes()).is_err(),
                "{invalid}"
            );
            assert_eq!(settings, accepted);
        }
    }
}
