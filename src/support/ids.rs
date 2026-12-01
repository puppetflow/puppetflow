use laravel::str;

/// A public identifier such as `flow_a1B2c3D4e5F6`, which keeps existing URLs and storage paths stable.
pub fn generate(prefix: &str) -> String {
    format!("{prefix}_{}", str::random(12))
}
