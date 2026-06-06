pub const RESOURCE_ROUTES: &[(&str, &str)] = &[
    ("GET", "/v1/{resource}"),
    ("POST", "/v1/{resource}"),
    ("GET", "/v1/{resource}/{id}"),
    ("PUT", "/v1/{resource}/{id}"),
    ("PATCH", "/v1/{resource}/{id}"),
    ("DELETE", "/v1/{resource}/{id}"),
    ("POST", "/v1/{resource}/{id}/import"),
];

pub const METADATA_ROUTES: &[(&str, &str)] = &[];
