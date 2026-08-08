//! HTTP-layer building blocks shared by the dynamic data-plane handlers:
//! query-string parsing (`_limit`/`_offset`/`_sort`/`fields`/`field__op`) and
//! the `?include=` path parser for JSON:API sideloading.

pub(crate) mod include_query;
pub(crate) mod list_query;
