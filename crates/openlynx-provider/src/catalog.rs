//! The model suggestions exposed by the local console.

use crate::{PROVIDERS, Provider, find};
use anyhow::{Context, Result, ensure};
use serde::de::{self, MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::value::RawValue;
use std::borrow::Cow;
use std::collections::{BTreeMap, HashSet};
use std::fmt;

/// Maximum size of the console's serialized catalog cache.
pub const MAX_CACHE_BYTES: usize = 1 << 20;

/// A complete set of suggestions for the built-in providers.
#[derive(Clone, Debug, Serialize)]
#[serde(transparent)]
pub struct Catalog(Vec<Entry>);

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    id: String,
    name: String,
    models: Vec<String>,
}

impl Entry {
    fn new(provider: &Provider, models: Vec<String>) -> Self {
        Self {
            id: provider.id.into(),
            name: provider.name.into(),
            models,
        }
    }
}

impl Catalog {
    /// The offline snapshot, retaining the bundled suggestion order.
    pub fn bundled() -> Self {
        Self(
            PROVIDERS
                .iter()
                .map(|provider| {
                    Entry::new(
                        provider,
                        provider.models.iter().map(|&id| id.into()).collect(),
                    )
                })
                .collect(),
        )
    }

    /// Project the provider-keyed models.dev v1 feed onto the console catalog.
    pub fn from_models_dev(bytes: &[u8]) -> Result<Self> {
        let mut by_provider = BTreeMap::new();
        let mut remaining = MAX_CACHE_BYTES;
        visit_entries(bytes, |id, value| {
            let Some(provider) = find(&id) else {
                return Ok(());
            };
            ensure!(
                !by_provider.contains_key(provider.id),
                "duplicate catalog provider"
            );
            let record: FeedProvider = object(value)?;
            ensure!(record.id == id, "catalog provider ID mismatch");
            let mut models = Vec::new();
            visit_entries(record.models.get().as_bytes(), |id, value| {
                // Account for at least the ID, two JSON quotes and its array separator.
                remaining = remaining
                    .checked_sub(id.len() + 3)
                    .context("model catalog too large")?;
                let model: FeedModel = object(value)?;
                ensure!(model.id == id, "catalog model ID mismatch");
                models.push(id);
                Ok(())
            })?;
            models.sort_unstable();
            by_provider.insert(provider.id, models);
            Ok(())
        })?;
        Self::complete(by_provider)
    }

    /// Validate a persisted console catalog before using its suggestions.
    pub fn from_cache(json: &str) -> Result<Self> {
        ensure!(json.len() <= MAX_CACHE_BYTES, "model catalog too large");
        let rows: [&RawValue; PROVIDERS.len()] = serde_json::from_str(json)?;
        let mut by_provider = BTreeMap::new();
        for raw in rows {
            let entry: Entry = object(raw)?;
            let provider = find(&entry.id).context("unknown cached provider")?;
            ensure!(entry.name == provider.name, "cached provider name mismatch");
            by_provider.insert(provider.id, entry.models);
        }
        Self::complete(by_provider)
    }

    /// Keep usable suggestions in their original order, with at least one per provider.
    pub fn retain_supported(mut self, accepts: impl Fn(&str, &str) -> bool) -> Result<Self> {
        for entry in &mut self.0 {
            entry.models.retain(|model| accepts(&entry.id, model));
            ensure!(
                !entry.models.is_empty(),
                "no supported models for {}",
                entry.id
            );
        }
        Ok(self)
    }

    fn complete(mut by_provider: BTreeMap<&str, Vec<String>>) -> Result<Self> {
        let mut entries = Vec::with_capacity(PROVIDERS.len());
        for provider in PROVIDERS {
            let models = by_provider
                .remove(provider.id)
                .with_context(|| format!("missing catalog provider {}", provider.id))?;
            ensure!(!models.is_empty(), "empty model list for {}", provider.id);
            let mut seen = HashSet::with_capacity(models.len());
            for id in &models {
                ensure!(
                    !id.is_empty() && id.trim() == id && !id.chars().any(char::is_control),
                    "invalid model ID for {}",
                    provider.id
                );
                ensure!(seen.insert(id), "duplicate model ID for {}", provider.id);
            }
            entries.push(Entry::new(provider, models));
        }
        Ok(Self(entries))
    }
}

#[derive(Deserialize)]
struct FeedProvider<'a> {
    #[serde(borrow)]
    id: Cow<'a, str>,
    models: &'a RawValue,
}

#[derive(Deserialize)]
struct FeedModel<'a> {
    #[serde(borrow)]
    id: Cow<'a, str>,
}

fn object<'a, T: Deserialize<'a>>(raw: &'a RawValue) -> Result<T> {
    // Serde ordinarily accepts positional arrays when decoding structs.
    ensure!(raw.get().starts_with('{'), "expected a catalog object");
    Ok(serde_json::from_str(raw.get())?)
}

/// Borrow one value at a time to skip unrelated metadata and retain duplicate keys for validation.
fn visit_entries<'a>(
    input: &'a [u8],
    visit: impl FnMut(String, &'a RawValue) -> Result<()>,
) -> Result<()> {
    struct Entries<F>(F);
    impl<'de, F> Visitor<'de> for Entries<F>
    where
        F: FnMut(String, &'de RawValue) -> Result<()>,
    {
        type Value = ();

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("a catalog object")
        }

        fn visit_map<A: MapAccess<'de>>(mut self, mut map: A) -> Result<(), A::Error> {
            while let Some((key, value)) = map.next_entry()? {
                (self.0)(key, value).map_err(de::Error::custom)?;
            }
            Ok(())
        }
    }
    let mut decoder = serde_json::Deserializer::from_slice(input);
    (&mut decoder).deserialize_map(Entries(visit))?;
    Ok(decoder.end()?)
}
