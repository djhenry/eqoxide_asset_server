//! Explicit same-name supplemental texture sources for the tiled model preview.

use crate::eqg::archive::{safe_name, Archive, ArchiveLimits};
use anyhow::{ensure, Context, Result};
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};

/// Allow selected missing model textures to resolve from one named archive.
#[derive(Debug)]
pub struct Q16ModelTextureProvider {
    pub archive: PathBuf,
    pub members: Vec<String>,
}

/// Exact supplemental members used by this bake, independent of machine paths.
#[derive(Debug, Serialize)]
pub struct ModelTextureProviderUsage {
    pub archive_blake3: String,
    pub members: Vec<String>,
}

pub(super) struct ModelTextureProvider {
    archive: Archive,
    members: BTreeMap<String, String>,
    used: BTreeSet<String>,
}

impl ModelTextureProvider {
    pub fn open(
        config: &Q16ModelTextureProvider,
        primary: &Archive,
        limits: &ArchiveLimits,
    ) -> Result<Self> {
        ensure!(
            !config.members.is_empty(),
            "model texture provider requires selected members"
        );
        ensure!(
            config.members.len() <= limits.max_archive_members,
            "model texture provider member count limit exceeded"
        );
        let archive = Archive::open(&config.archive, limits)
            .context("open model texture provider archive")?;
        let mut members = BTreeMap::new();
        for requested in &config.members {
            safe_name(requested, limits.max_name_bytes)?;
            let key = requested.to_ascii_lowercase();
            ensure!(
                !primary.members.contains_key(&key),
                "model texture provider would override local member {requested:?}"
            );
            let (exact, _) = archive
                .exact(requested, limits.max_name_bytes)
                .with_context(|| format!("model texture provider for {requested:?}"))?;
            ensure!(
                members.insert(key, exact).is_none(),
                "duplicate model texture provider member {requested:?}"
            );
        }
        Ok(Self {
            archive,
            members,
            used: BTreeSet::new(),
        })
    }

    pub fn resolve<'a>(
        &'a mut self,
        primary: &'a mut Archive,
        requested: &str,
        max_name_bytes: usize,
    ) -> Result<(&'a mut Archive, String)> {
        safe_name(requested, max_name_bytes)?;
        let key = requested.to_ascii_lowercase();
        if let Some((exact, _)) = primary.members.get(&key).cloned() {
            return Ok((primary, exact));
        }
        let exact = self
            .members
            .get(&key)
            .with_context(|| format!("missing archive member {requested:?}"))?;
        self.used.insert(exact.clone());
        Ok((&mut self.archive, exact.clone()))
    }

    pub fn finish(mut self) -> Result<Option<ModelTextureProviderUsage>> {
        self.archive
            .snapshot
            .verify()
            .context("verify model texture provider archive")?;
        if self.used.is_empty() {
            return Ok(None);
        }
        Ok(Some(ModelTextureProviderUsage {
            archive_blake3: self.archive.snapshot.hash,
            members: self.used.into_iter().collect(),
        }))
    }
}
