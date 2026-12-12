use laravel::model::join_row;

/// Join row for user ↔ role assignments.
#[join_row(table = "_role_user")]
pub struct RoleUser {}
