//! Gap test for plan M12: generating frames outside a Tokio runtime is an
//! error, not a panic.

use std::num::NonZeroUsize;
use std::sync::Arc;

use pjson_rs::application::{
    ApplicationError,
    commands::GenerateFramesCommand,
    handlers::{CommandHandlerGat, command_handlers::SessionCommandHandler},
};
use pjson_rs::domain::{
    ports::NoopDictionaryStore,
    value_objects::{Priority, SessionId, StreamId},
};
use pjson_rs::infrastructure::adapters::{
    GatInMemoryStreamRepository, InMemoryEventPublisher, InMemoryFrameStore,
};

#[test]
fn test_generate_frames_without_a_tokio_runtime_is_an_error() {
    let handler = SessionCommandHandler::new(
        Arc::new(GatInMemoryStreamRepository::new()),
        Arc::new(InMemoryEventPublisher::new()),
        Arc::new(NoopDictionaryStore),
        Arc::new(InMemoryFrameStore::new()),
    );
    let command = GenerateFramesCommand {
        session_id: SessionId::new().into(),
        stream_id: StreamId::new().into(),
        priority_threshold: Priority::MEDIUM.into(),
        max_frames: NonZeroUsize::MIN,
    };

    let result = futures::executor::block_on(CommandHandlerGat::handle(&handler, command));

    assert!(
        matches!(result, Err(ApplicationError::Logic(_))),
        "{result:?}"
    );
}
