//! eqoxide_asset_server — derived-asset delivery for EQEmu.

pub mod audio;
pub mod audio_encode;
#[cfg(feature = "editable-visual")]
pub mod editable_visual;
#[cfg(feature = "editable-visual")]
pub mod material_edit;
pub mod auth;
pub mod zone;
pub mod build;
pub mod cas;
pub mod chunker;
pub mod convert;
pub mod db;
pub mod manifest;
pub mod compatibility;
pub mod server;
pub mod sync_client;
pub mod bsp_regions;
pub mod zone_source;
pub mod eqg;
mod png_stream;
pub mod static_scene;
pub mod static_collision;
pub mod static_scene_descriptor;
pub mod source_material;
pub mod wld_collision;
pub mod wld_association;
pub mod wld_associated_terrain;

pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[cfg(test)]
mod tests {
    #[test]
    fn version_is_nonempty() {
        assert!(!super::version().is_empty());
    }
}

pub mod wld_visual;
pub mod wld_scene_package;
