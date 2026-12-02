use laravel::console::{Console, command};
use laravel::crypt;
use laravel::db::{self, Values, col};

/// Encrypt existing unencrypted variable values in the database
#[command("variables:encrypt")]
pub async fn encrypt(
    /// Show what would be encrypted without changing data
    #[arg(long)]
    dry_run: bool,
    console: &mut Console,
) -> laravel::Result<()> {
    let rows: Vec<(String, String, Option<String>)> =
        db::table("user_variables").select(["id", "key", "value"]).get().await?;

    let mut encrypted = 0;
    let mut skipped = 0;
    for (id, key, value) in rows {
        let Some(value) = value.filter(|value| !value.is_empty()) else {
            skipped += 1;
            continue;
        };
        if crypt::decrypt_string(&value).is_ok() {
            skipped += 1;
            continue;
        }

        if dry_run {
            console.line(format!("Would encrypt: [{id}] {key}"));
            encrypted += 1;
            continue;
        }

        db::table("user_variables")
            .filter(col("id").eq(id.as_str()))
            .update(Values::new().set("value", crypt::encrypt_string(&value)?))
            .await?;
        encrypted += 1;
    }

    let label = if dry_run { "Would encrypt" } else { "Encrypted" };
    console.info(format!("{label}: {encrypted} variable(s). Skipped: {skipped}."));

    Ok(())
}
