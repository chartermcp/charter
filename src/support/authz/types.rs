use std::fmt;
use std::str::FromStr;

use laravel::prelude::Enum;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::error::AuthzError;

/// CRUD action on a resource permission.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Enum, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Create,
    Read,
    Update,
    Delete,
}

impl Action {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Create => "create",
            Self::Read => "read",
            Self::Update => "update",
            Self::Delete => "delete",
        }
    }

    pub fn all() -> [Self; 4] {
        [Self::Create, Self::Read, Self::Update, Self::Delete]
    }
}

impl FromStr for Action {
    type Err = AuthzError;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        match raw {
            "create" => Ok(Self::Create),
            "read" => Ok(Self::Read),
            "update" => Ok(Self::Update),
            "delete" => Ok(Self::Delete),
            other => Err(AuthzError::UnknownAction(other.to_string())),
        }
    }
}

impl fmt::Display for Action {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Right-hand side of a filter or check comparison.
#[derive(Clone, Debug, PartialEq)]
pub enum Expected {
    Claim(String),
    Literal(Value),
}

/// Related-table membership for `in` / `nin` filters.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RefTable {
    pub table: String,
    pub field: String,
    pub claim_field: String,
}

/// Comparison operators shared by equality/ordering filter atoms.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompareOp {
    Eq,
    Neq,
    Gt,
    Gte,
    Lt,
    Lte,
}

impl CompareOp {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Eq => "eq",
            Self::Neq => "neq",
            Self::Gt => "gt",
            Self::Gte => "gte",
            Self::Lt => "lt",
            Self::Lte => "lte",
        }
    }

    pub fn sql(self) -> &'static str {
        match self {
            Self::Eq => "=",
            Self::Neq => "<>",
            Self::Gt => ">",
            Self::Gte => ">=",
            Self::Lt => "<",
            Self::Lte => "<=",
        }
    }
}

impl FromStr for CompareOp {
    type Err = AuthzError;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        match raw {
            "eq" => Ok(Self::Eq),
            "neq" => Ok(Self::Neq),
            "gt" => Ok(Self::Gt),
            "gte" => Ok(Self::Gte),
            "lt" => Ok(Self::Lt),
            "lte" => Ok(Self::Lte),
            other => Err(AuthzError::UnsupportedFilterOp(other.to_string())),
        }
    }
}

/// A parsed permission filter clause.
#[derive(Clone, Debug, PartialEq)]
pub enum Filter {
    Compare {
        field: String,
        op: CompareOp,
        expected: Expected,
    },
    In {
        field: String,
        values: Vec<Value>,
    },
    Nin {
        field: String,
        values: Vec<Value>,
    },
    InRef {
        field: String,
        claim: String,
        ref_table: RefTable,
    },
    NinRef {
        field: String,
        claim: String,
        ref_table: RefTable,
    },
    IsNull {
        field: String,
    },
    IsNotNull {
        field: String,
    },
    /// AND of filters within one permission row (used when merging multi-atom groups).
    And(Vec<Filter>),
    Or(Vec<Filter>),
}

/// A parsed write check applied on create/update.
#[derive(Clone, Debug, PartialEq)]
pub enum Check {
    Eq { field: String, expected: Expected },
    In { field: String, values: Vec<Value> },
}
