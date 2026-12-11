use laravel::config::Section;

#[derive(Debug, Clone, Section)]
pub struct Charter {
    /// Run pending migrations when the application boots.
    #[env("CHARTER_AUTO_MIGRATE", default = true)]
    pub auto_migrate: bool,
}
