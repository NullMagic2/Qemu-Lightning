//! Module: lightning.contracts.adapter
//! Purpose: Identify the native WDDM adapter to its Venus ICD and D3D12 UMD, and classify
//! `UMDRIVERPRIVATE` `QueryAdapterInfo` requests in `#![no_std]` Rust.
//! Created: 2026-10-09

use crate::{memory, transport};

pub const MAGIC: u32 = u32::from_le_bytes(*b"QLGA");
pub const VERSION: u32 = 1;
pub const RENDER_PROTOCOL_VERSION: u32 = 6;
/// FL11 texture extent. Scanout mode limits are independent of resource extents.
pub const MAXIMUM_DIMENSION: u32 = 16_384;
pub const INFO_BYTES: u32 = core::mem::size_of::<AdapterInfo>() as u32;

pub const IDENTITY_VERSION: u32 = 1;
pub const IDENTITY_BYTES: u32 = core::mem::size_of::<AdapterIdentity>() as u32;
pub const QUERY_ADAPTER_IDENTITY: u32 = u32::from_le_bytes(*b"QLGI");

#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AdapterIdentity {
    pub magic: u32,
    pub version: u32,
    pub size: u32,
    pub reserved0: u32,
    pub luid_low: u32,
    pub luid_high: i32,
    pub pci_vendor_id: u32,
    pub pci_device_id: u32,
    pub node_mask: u32,
    pub reserved: [u32; 3],
}

impl AdapterIdentity {
    /// Construct a started adapter identity for a non-zero Windows LUID.
    pub const fn from_luid(luid_low: u32, luid_high: i32) -> Option<Self> {
        if luid_low == 0 && luid_high == 0 {
            return None;
        }
        Some(Self {
            magic: MAGIC,
            version: IDENTITY_VERSION,
            size: IDENTITY_BYTES,
            reserved0: 0,
            luid_low,
            luid_high,
            pci_vendor_id: memory::VENDOR_ID,
            pci_device_id: memory::DEVICE_ID,
            node_mask: 1,
            reserved: [0; 3],
        })
    }

    pub fn valid(&self) -> bool {
        self.magic == MAGIC
            && self.version == IDENTITY_VERSION
            && self.size == IDENTITY_BYTES
            && self.reserved0 == 0
            && (self.luid_low != 0 || self.luid_high != 0)
            && self.pci_vendor_id != 0
            && self.pci_vendor_id <= u16::MAX as u32
            && self.pci_device_id != 0
            && self.pci_device_id <= u16::MAX as u32
            && self.node_mask != 0
            && self.reserved == [0; 3]
    }

    pub fn matches_native_luid(&self, luid_low: u32, luid_high: i32) -> bool {
        self.valid()
            && self.luid_low == luid_low
            && self.luid_high == luid_high
            && self.pci_vendor_id == memory::VENDOR_ID
            && self.pci_device_id == memory::DEVICE_ID
    }
}

pub const BLOB_BUDGET_VERSION: u32 = 1;
pub const BLOB_BUDGET_BYTES: u32 = core::mem::size_of::<BlobBudget>() as u32;
pub const QUERY_BLOB_BUDGET: u32 = u32::from_le_bytes(*b"QLGB");

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct BlobBudget {
    pub magic: u32,
    pub version: u32,
    pub size: u32,
    pub reserved: u32,
    pub luid_low: u32,
    pub luid_high: i32,
    pub limit_bytes: u64,
    pub used_bytes: u64,
    pub aperture_bytes: u64,
    pub reserved_tail: u64,
}

impl BlobBudget {
    pub const fn stamp(&mut self) {
        self.magic = MAGIC;
        self.version = BLOB_BUDGET_VERSION;
        self.size = BLOB_BUDGET_BYTES;
        self.reserved = 0;
        self.reserved_tail = 0;
    }

    pub fn valid_for(&self, luid_low: u32, luid_high: i32) -> bool {
        self.magic == MAGIC
            && self.version == BLOB_BUDGET_VERSION
            && self.size == BLOB_BUDGET_BYTES
            && self.reserved == 0
            && self.reserved_tail == 0
            && (self.luid_low, self.luid_high) == (luid_low, luid_high)
            && self.limit_bytes != 0
            && self.used_bytes <= self.limit_bytes
            && self.aperture_bytes.is_power_of_two()
            && (transport::APERTURE_BYTES..=transport::MAX_APERTURE_BYTES)
                .contains(&self.aperture_bytes)
    }
}

pub const QUERY_STARTUP_DIAGNOSTICS: u32 = u32::from_le_bytes(*b"QLGD");
pub const DIAGNOSTIC_VERSION: u32 = 2;
pub const DIAGNOSTIC_BYTES: u32 = core::mem::size_of::<StartupDiagnostics>() as u32;
pub const START_ADDED: u32 = 0;
pub const START_LIFECYCLE: u32 = 1;
pub const START_DEVICE_INFO: u32 = 2;
pub const START_ARENA_MAP: u32 = 3;
pub const START_ARENA_ATTACH: u32 = 4;
pub const START_VENUS: u32 = 5;
pub const START_COMPLETION: u32 = 6;
pub const START_ENGINE: u32 = 7;
pub const START_WORKER_INITIALIZE: u32 = 8;
pub const START_INTERRUPT_ENABLE: u32 = 9;
pub const START_WORKER_START: u32 = 10;
pub const START_READY: u32 = 11;
pub const DIAGNOSTIC_STARTED: u32 = 1;
pub const DIAGNOSTIC_STOPPING: u32 = 1 << 1;
pub const DIAGNOSTIC_INTERRUPTS_READY: u32 = 1 << 2;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct StartupDiagnostics {
    pub magic: u32,
    pub version: u32,
    pub size: u32,
    pub start_stage: u32,
    pub start_status: i32,
    pub cleanup_status: i32,
    pub interrupt_count: u32,
    pub dpc_count: u32,
    pub flags: u32,
    pub reserved: u32,
}

impl StartupDiagnostics {
    pub const fn snapshot(
        start_stage: u32,
        start_status: i32,
        cleanup_status: i32,
        interrupt_count: u32,
        dpc_count: u32,
        pnp_flags: u32,
        interrupts_ready: bool,
    ) -> Self {
        let flags = if interrupts_ready {
            pnp_flags | DIAGNOSTIC_INTERRUPTS_READY
        } else {
            pnp_flags
        };
        Self {
            magic: QUERY_STARTUP_DIAGNOSTICS,
            version: DIAGNOSTIC_VERSION,
            size: DIAGNOSTIC_BYTES,
            start_stage,
            start_status,
            cleanup_status,
            interrupt_count,
            dpc_count,
            flags,
            reserved: 0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AdapterInfo {
    pub magic: u32,
    pub version: u32,
    pub size: u32,
    pub render_protocol_version: u32,
    pub private_commands: u64,
    pub maximum_dimension: u32,
    pub reserved: u32,
}

impl AdapterInfo {
    pub const fn new() -> Self {
        Self {
            magic: MAGIC,
            version: VERSION,
            size: INFO_BYTES,
            render_protocol_version: RENDER_PROTOCOL_VERSION,
            private_commands: 0,
            maximum_dimension: MAXIMUM_DIMENSION,
            reserved: 0,
        }
    }

    pub fn valid(&self) -> bool {
        *self == Self::new()
    }
}

impl Default for AdapterInfo {
    fn default() -> Self {
        Self::new()
    }
}

/// Classification of `DXGKQAITYPE_UMDRIVERPRIVATE` requests (converted from `miniport_query.c`).
pub const PRIVATE_QUERY_INVALID_PARAMETER: i32 = -1;
pub const PRIVATE_QUERY_NOT_SUPPORTED: i32 = -2;
pub const PRIVATE_QUERY_KIND_INFO: i32 = 1;
pub const PRIVATE_QUERY_KIND_IDENTITY: i32 = 2;
pub const PRIVATE_QUERY_KIND_BLOB_BUDGET: i32 = 3;
pub const PRIVATE_QUERY_KIND_DIAGNOSTICS: i32 = 4;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PrivateQuery {
    AdapterInfo,
    Identity,
    BlobBudget,
    StartupDiagnostics,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PrivateQueryError {
    InvalidParameter,
    NotSupported,
}

pub fn classify_private_query(
    input: Option<&[u8]>,
    input_size: usize,
    output_size: usize,
) -> Result<PrivateQuery, PrivateQueryError> {
    if input_size == 0 {
        return match output_size as u32 {
            IDENTITY_BYTES => Ok(PrivateQuery::Identity),
            BLOB_BUDGET_BYTES => Ok(PrivateQuery::BlobBudget),
            DIAGNOSTIC_BYTES => Ok(PrivateQuery::StartupDiagnostics),
            INFO_BYTES => Ok(PrivateQuery::AdapterInfo),
            _ => Err(PrivateQueryError::InvalidParameter),
        };
    }
    if input_size == core::mem::size_of::<u32>() {
        let Some(bytes) = input.filter(|b| b.len() == core::mem::size_of::<u32>()) else {
            return Err(PrivateQueryError::InvalidParameter);
        };
        let selector = u32::from_le_bytes(bytes.try_into().unwrap());
        return match selector {
            QUERY_ADAPTER_IDENTITY if output_size as u32 == IDENTITY_BYTES => {
                Ok(PrivateQuery::Identity)
            }
            QUERY_BLOB_BUDGET if output_size as u32 == BLOB_BUDGET_BYTES => {
                Ok(PrivateQuery::BlobBudget)
            }
            QUERY_STARTUP_DIAGNOSTICS if output_size as u32 == DIAGNOSTIC_BYTES => {
                Ok(PrivateQuery::StartupDiagnostics)
            }
            QUERY_ADAPTER_IDENTITY | QUERY_BLOB_BUDGET | QUERY_STARTUP_DIAGNOSTICS => {
                Err(PrivateQueryError::InvalidParameter)
            }
            _ => Err(PrivateQueryError::NotSupported),
        };
    }
    Err(PrivateQueryError::InvalidParameter)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_LUID_LOW: u32 = 0x8137_42ab;
    const SAMPLE_LUID_HIGH: i32 = -37;

    #[test]
    fn legacy_and_new_query_shapes_are_distinct() {
        assert_eq!(INFO_BYTES, 32);
        assert_eq!(DIAGNOSTIC_BYTES, 40);
        assert_eq!(IDENTITY_BYTES, 48);
        assert_eq!(BLOB_BUDGET_BYTES, 56);
        assert!(AdapterInfo::new().valid());
        let id = AdapterIdentity::from_luid(SAMPLE_LUID_LOW, SAMPLE_LUID_HIGH).unwrap();
        assert!(id.valid() && id.matches_native_luid(SAMPLE_LUID_LOW, SAMPLE_LUID_HIGH));
        assert!(AdapterIdentity::from_luid(0, 0).is_none());
    }

    #[test]
    fn private_query_classifier_matches_wddm_contract() {
        assert_eq!(
            classify_private_query(None, 0, IDENTITY_BYTES as usize),
            Ok(PrivateQuery::Identity)
        );
        assert_eq!(
            classify_private_query(None, 0, BLOB_BUDGET_BYTES as usize),
            Ok(PrivateQuery::BlobBudget)
        );
        assert_eq!(
            classify_private_query(None, 0, DIAGNOSTIC_BYTES as usize),
            Ok(PrivateQuery::StartupDiagnostics)
        );
        assert_eq!(
            classify_private_query(None, 0, INFO_BYTES as usize),
            Ok(PrivateQuery::AdapterInfo)
        );
        assert_eq!(
            classify_private_query(None, 4, IDENTITY_BYTES as usize),
            Err(PrivateQueryError::InvalidParameter)
        );
        let sel = QUERY_ADAPTER_IDENTITY.to_le_bytes();
        assert_eq!(
            classify_private_query(Some(&sel), 4, IDENTITY_BYTES as usize),
            Ok(PrivateQuery::Identity)
        );
        assert_eq!(
            classify_private_query(Some(&sel), 4, (IDENTITY_BYTES - 1) as usize),
            Err(PrivateQueryError::InvalidParameter)
        );
        assert_eq!(
            classify_private_query(Some(&0u32.to_le_bytes()), 4, IDENTITY_BYTES as usize),
            Err(PrivateQueryError::NotSupported)
        );
    }

    #[test]
    fn identity_rejects_reserved_bits_and_invalid_pci_identity() {
        let base = AdapterIdentity::from_luid(SAMPLE_LUID_LOW, SAMPLE_LUID_HIGH).unwrap();
        let mut v = base;
        v.reserved[2] = 1;
        assert!(!v.valid());
        v = base;
        v.reserved0 = 1;
        assert!(!v.valid());
        v = base;
        v.node_mask = 0;
        assert!(!v.valid());
        v = base;
        v.pci_vendor_id = u32::MAX;
        assert!(!v.valid());
        v = base;
        v.pci_device_id = 0;
        assert!(!v.valid());
    }
}
