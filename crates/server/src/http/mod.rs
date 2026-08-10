//! HTTP-layer building blocks: bearer-token parsing shared by the auth
//! extractors, plus the dynamic data-plane handlers' query-string parsing
//! (`_limit`/`_offset`/`_sort`/`fields`/`field__op`) and `?include=` path
//! parser for JSON:API sideloading.

pub(crate) mod bearer_token;
pub(crate) mod include_query;
pub(crate) mod list_query;
pub(crate) mod query;
