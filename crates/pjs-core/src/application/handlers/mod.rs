//! Command and Query handlers implementing CQRS pattern with GAT-based traits
//!
//! Uses return-position `impl Future` in traits for zero-cost async
//! abstractions, matching the pattern used in domain ports.

pub mod command_handlers;
pub mod query_handlers;

use crate::application::ApplicationResult;
use std::future::Future;

/// Command handler trait for zero-cost async
///
/// The returned future is `Send` and statically dispatched, so there is no
/// boxing overhead. Implementors may write a plain `async fn handle`.
pub trait CommandHandlerGat<TCommand> {
    /// The response type for this command
    type Response;

    /// Handle the command and return a future
    fn handle(
        &self,
        command: TCommand,
    ) -> impl Future<Output = ApplicationResult<Self::Response>> + Send;
}

/// Query handler trait for zero-cost async
///
/// The returned future is `Send` and statically dispatched, so there is no
/// boxing overhead. Implementors may write a plain `async fn handle`.
pub trait QueryHandlerGat<TQuery> {
    /// The response type for this query
    type Response;

    /// Handle the query and return a future
    fn handle(
        &self,
        query: TQuery,
    ) -> impl Future<Output = ApplicationResult<Self::Response>> + Send;
}

// Legacy async_trait handlers removed - use GAT versions instead
