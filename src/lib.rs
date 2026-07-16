use std::fmt::Error;

#[derive(Debug, Clone)]
pub struct Ctx {
    pub verbosity: u8,
}

impl Ctx {
    pub fn new(verbosity: u8) -> Self {
        Self { verbosity }
    }
}

#[derive(Clone)]
pub struct AppState {}

impl AppState {
    pub fn new(_ctx: &Ctx) -> Result<Self, Error> {
        Ok(Self {})
    }
}
