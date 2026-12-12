use laravel::auth::{Authenticatable, RememberToken};
use laravel::hash::PasswordHash;
use laravel::model::{BelongsToMany, Faker, IntoCreate, create, factory, model};
use laravel::time::Timestamp;

use crate::models::{Role, RoleUser};

#[model]
#[derive(Authenticatable)]
pub struct User {
    pub id: u64,
    pub name: String,
    pub email: String,
    pub email_verified_at: Option<Timestamp>,
    #[serde(skip)]
    pub password: PasswordHash,
    #[serde(skip)]
    pub remember_token: Option<RememberToken>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to_many]
    pub roles: BelongsToMany<Role, RoleUser>,
}

impl User {
    pub async fn assign_role(&self, role: &Role) -> laravel::Result<()> {
        self.roles().attach(role).await?;
        Ok(())
    }

    pub async fn remove_role(&self, role: &Role) -> laravel::Result<()> {
        self.roles().detach(role).await?;
        Ok(())
    }

    pub async fn has_role(&self, name: &str) -> laravel::Result<bool> {
        Ok(self
            .roles()
            .query()
            .filter(Role::deleted_at.is_null() & Role::name.eq(name))
            .count()
            .await?
            > 0)
    }

    pub async fn has_any_role(&self, names: &[&str]) -> laravel::Result<bool> {
        if names.is_empty() {
            return Ok(false);
        }

        let names = names.iter().map(|name| (*name).to_string()).collect::<Vec<_>>();

        Ok(self
            .roles()
            .query()
            .filter(Role::deleted_at.is_null() & Role::name.is_in(names))
            .count()
            .await?
            > 0)
    }
}

#[factory(User)]
pub struct UserFactory;

impl UserFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<User> {
        create!(User {
            name: fake.name(),
            email: fake.unique().email(),
            email_verified_at: laravel::now(),
            password: "password",
        })
    }

    pub fn unverified(self) -> Self {
        self.state(|user, _| user.email_verified_at(None::<Timestamp>))
    }
}
