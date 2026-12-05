//! HSSK throttled API client and tolerant JSON response adapters.

pub mod adapters;
pub mod client;

pub use adapters::{extract_patient_ref, extract_record_id, find_patient_list};
pub use client::{HsskApiClient, build_api_headers};
pub use nexa_platform::api::adapters::DriftTracker;
pub use nexa_platform::api::client::LogCallback;
pub use nexa_platform::api::transport::{ApiTransport, DynTransport};
