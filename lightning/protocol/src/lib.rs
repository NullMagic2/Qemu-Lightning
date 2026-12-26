//! Module: lightning.protocol
//! Purpose: Shared pure-Rust framing, tree transfer, media, HTML, URI-list, SHA-256, and package bundle primitives.
//! Created: 2026-12-24
//! Architecture: Pure std crate shared by lightning-manager, lightning-guest-packages, and Windows transfer helpers.
pub mod apps_wire;
pub mod bundle;
pub mod ffi;
pub mod html;
pub mod media;
pub mod progress;
pub mod sha256;
pub mod tree;
pub mod uri_list;
pub mod viewer_wire;
pub mod wire;
