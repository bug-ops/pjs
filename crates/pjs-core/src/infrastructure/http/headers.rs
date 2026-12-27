//! Names of the non-standard headers of the HTTP API, shared by the code that
//! reads or writes them and by the CORS allow and expose lists.

use axum::http::HeaderName;

pub(crate) const API_KEY: HeaderName =
    HeaderName::from_static(crate::infrastructure::API_KEY_HEADER_NAME);
pub(crate) const RATE_LIMIT_LIMIT: HeaderName = HeaderName::from_static("x-ratelimit-limit");
pub(crate) const RATE_LIMIT_REMAINING: HeaderName =
    HeaderName::from_static("x-ratelimit-remaining");
pub(crate) const RATE_LIMIT_RESET: HeaderName = HeaderName::from_static("x-ratelimit-reset");
pub(crate) const TOTAL_COUNT: HeaderName = HeaderName::from_static("x-total-count");
