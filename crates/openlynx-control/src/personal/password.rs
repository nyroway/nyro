//! Private verifier storage for the personal web console.
use super::{Error, Store, inspect_schema};
use argon2::{
    Algorithm, Argon2, PasswordHasher, PasswordVerifier, Version,
    password_hash::{
        PasswordHash, PasswordHashString, Salt, SaltString,
        rand_core::{OsRng, RngCore},
    },
};
use sqlx::SqliteConnection;

const MAX_PASSWORD_BYTES: usize = 1024;

/// A salted verifier. Only the personal store can read its encoded representation.
#[derive(Clone)]
pub struct ConsolePassword(PasswordHashString);

impl ConsolePassword {
    pub fn hash(plaintext: &str) -> Result<Self, Error> {
        if !(1..=MAX_PASSWORD_BYTES).contains(&plaintext.len()) {
            return Err(Error::InvalidResource(
                "password must contain 1 to 1024 UTF-8 bytes",
            ));
        }
        let mut random = [0; Salt::RECOMMENDED_LENGTH];
        OsRng
            .try_fill_bytes(&mut random)
            .map_err(|_| Error::Storage)?;
        let salt = SaltString::encode_b64(&random).map_err(|_| Error::Storage)?;
        let hash = Argon2::default()
            .hash_password(plaintext.as_bytes(), &salt)
            .map_err(|_| Error::Storage)?;
        Ok(Self(hash.serialize()))
    }

    pub fn verifies(&self, plaintext: &str) -> bool {
        (1..=MAX_PASSWORD_BYTES).contains(&plaintext.len())
            && Argon2::default()
                .verify_password(plaintext.as_bytes(), &self.0.password_hash())
                .is_ok()
    }

    fn from_storage(value: &str) -> Result<Self, Error> {
        let hash = PasswordHash::new(value).map_err(|_| Error::Schema)?;
        let salt = hash.salt.ok_or(Error::Schema)?;
        let salt_len = salt
            .decode_b64(&mut [0; 32])
            .map_err(|_| Error::Schema)?
            .len();
        // The verifier uses costs embedded in the PHC string. Bound them before accepting it.
        if hash.algorithm != Algorithm::Argon2id.ident()
            || hash.version != Some(Version::V0x13.into())
            || hash.params.iter().count() != 3
            || !matches!(hash.params.get_decimal("m"), Some(19_456..=65_536))
            || !matches!(hash.params.get_decimal("t"), Some(2..=4))
            || !matches!(hash.params.get_decimal("p"), Some(1..=4))
            || salt_len < Salt::RECOMMENDED_LENGTH
            || hash.hash.is_none_or(|output| output.len() != 32)
        {
            return Err(Error::Schema);
        }
        Ok(Self(hash.serialize()))
    }
}

pub(super) async fn read(db: &mut SqliteConnection) -> Result<Option<ConsolePassword>, Error> {
    // Check the record length before SQLite materializes a corrupt oversized verifier.
    let value: Option<String> = sqlx::query_scalar(
        "SELECT console_password_hash FROM settings WHERE id = 1
         AND (console_password_hash IS NULL OR octet_length(console_password_hash) <= 256)",
    )
    .fetch_one(db)
    .await
    .map_err(|_| Error::Schema)?;
    value
        .as_deref()
        .map(ConsolePassword::from_storage)
        .transpose()
}

impl Store {
    pub async fn console_password(&mut self) -> Result<Option<ConsolePassword>, Error> {
        self.ensure_ready()?;
        if inspect_schema(&mut self.db).await?.ok_or(Error::Schema)? < 4 {
            return Ok(None);
        }
        read(&mut self.db).await
    }

    pub async fn set_console_password(
        &mut self,
        password: Option<&ConsolePassword>,
    ) -> Result<(), Error> {
        self.ensure_ready()?;
        self.update_text_setting(
            "UPDATE settings SET console_password_hash = ? WHERE id = 1",
            password.map(|password| password.0.as_str()),
        )
        .await
    }
}
