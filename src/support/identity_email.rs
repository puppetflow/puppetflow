use unicode_normalization::UnicodeNormalization;

/// The canonical form that the `users` table's check constraint and unique index expect.
pub fn normalize(email: &str) -> String {
    email.trim().nfc().collect::<String>().to_lowercase()
}
