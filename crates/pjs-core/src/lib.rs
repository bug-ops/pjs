//! # PJS Core
//!
//! Core types and protocols for the Priority JSON Streaming Protocol.
//! This crate provides zero-copy JSON parsing, priority-based streaming,
//! and schema-aware compression.

#![deny(unsafe_code)]
#![warn(missing_docs)]

pub mod application;
pub mod compression;
pub mod config;
pub mod domain;
pub mod error;
pub mod global_alloc;
pub mod infrastructure;
mod json_tree;
pub mod parser;
pub mod security;
mod serialized_len;
pub mod stream;
#[cfg(test)]
mod test_support;

// Global allocator diagnostics
pub use global_alloc::global_allocator_name;

// Domain layer exports
pub use domain::{
    DomainError,
    DomainEvent,
    DomainResult,
    Frame as DomainFrame,
    JsonPath,
    PathSegment,
    Priority,
    SessionId,
    Stream,
    StreamId,
    StreamSession,
    // GAT-based domain ports (zero-cost async abstractions)
    ports::{EventPublisherGat, StreamRepositoryGat, StreamStoreGat},
    services::ValidationService,
    value_objects::{
        JsonData, Schema, SchemaId, SchemaType, SchemaValidationError, SchemaValidationResult,
    },
};

// Events exports
pub use domain::events::{PriorityDistribution, PriorityPercentages};

// Application layer exports
pub use application::{
    ApplicationError, ApplicationResult, commands,
    dto::{
        SchemaDefinitionDto, SchemaMetadataDto, SchemaRegistrationDto, ValidationErrorDto,
        ValidationRequestDto, ValidationResultDto,
    },
    queries,
};

// Configuration exports
pub use config::{
    ConfigError, ParserConfig, PjsConfig, SecurityConfig, SimdConfig, StreamingConfig, Validate,
    Validated, ValidatedCompressionConfig, ValidatedSecurityConfig,
    security::{BufferLimits, JsonLimits, NetworkLimits, RateLimitingConfig, SessionLimits},
};

// Compression exports
pub use compression::{
    CompressedData, CompressionConfig, CompressionStrategy, SchemaAnalyzer, SchemaCompressor,
    secure::{
        ByteCodec, CompressionQuality, DecompressionContextStats, SecureCompressedData,
        SecureCompressor, SecureDecompressionContext,
    },
};

// Streaming exports
pub use error::{Error, Result};
#[cfg(feature = "websocket-server")]
pub use infrastructure::websocket::SecureWebSocketHandler;
pub use parser::{LazyParser, ZeroCopyParser};
pub use security::{
    ClientRateLimiter, CompressionBombConfig, CompressionBombDetector, CompressionBombProtector,
    CompressionStats as BombCompressionStats, DepthTracker, RateLimitConfig, RateLimitError,
    RateLimitGuard, RateLimitStats, SecurityValidator,
};
pub use stream::{
    CompressedFrame, CompressionStats, DecompressionMetadata, DecompressionStats,
    JsonReconstructor, PriorityStreamer, ProcessResult, StreamFrame, StreamProcessor,
    StreamProcessorConfig, StreamStats, StreamingCompressor, StreamingDecompressor,
};

/// Re-export commonly used types
pub mod prelude {
    pub use super::{
        ApplicationError, ApplicationResult, DomainError, DomainEvent, DomainFrame, DomainResult,
        Error, JsonData, JsonPath, JsonReconstructor, PathSegment, Priority, PriorityDistribution,
        PriorityPercentages, ProcessResult, Result, Schema, SchemaId, SchemaRepository, SchemaType,
        SchemaValidationError, SessionId, Stream, StreamId, StreamProcessor, StreamSession,
        ValidationService,
    };
}

// Infrastructure exports for schema validation
pub use infrastructure::SchemaRepository;
