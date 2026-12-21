// SPDX-License-Identifier: Apache-2.0
//! P2P federated Beacon queries without a central coordinator.

pub mod beacon_hook;
pub mod client;
pub mod rate_limit;
pub mod types;

pub use beacon_hook::BeaconPeerFederation;
pub use client::{
    legacy_envelope_from_params, query_envelope_from_params, BeaconQueryParams, FederationClient,
};
pub use types::{FederationRuntime, FerrumPeer, PeerQueryResult};
