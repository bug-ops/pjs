//! Ports - Domain interfaces for external dependencies
//!
//! Defines contracts that infrastructure adapters must implement.
//! These are the domain's view of what it needs from the outside world.
//!
//! This module implements the Ports and Adapters pattern (Hexagonal Architecture)
//! by defining abstract interfaces that decouple the domain from infrastructure concerns.

pub mod dictionary_store;
pub mod gat;
pub mod repositories;
pub mod ticket_store;

// Dictionary store port
pub use dictionary_store::{DictionaryFuture, DictionaryStore, NoopDictionaryStore};

// Ticket store port
pub use ticket_store::{
    TicketDigest, TicketInsertError, TicketStore, TicketStoreUnavailable, TicketTtl,
    TicketTtlOutOfRange,
};

// GAT traits (canonical interfaces)
pub use gat::{EventPublisherGat, FrameStoreGat, FrameStorePage, StreamRepositoryGat};

// Supporting types only (no async_trait traits)
pub use repositories::{
    EvictedSession, OwnerFilter, Pagination, PriorityDistribution, SessionPagination,
    SessionQueryCriteria, SessionQueryCriteriaBuilder, SessionQueryResult, SessionSortField,
    SortOrder, SystemTotals,
};

// Legacy async_trait implementations removed - use GAT versions instead

// Time provider port (defined in the domain crate so entities can use it)
pub use pjson_rs_domain::clock::{SystemTimeProvider, TimeProvider};
