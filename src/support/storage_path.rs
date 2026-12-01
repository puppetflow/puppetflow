/// Spreads a prefixed id over nested directories, so `user_abc` becomes `a/b/c`.
pub fn split(id: &str) -> String {
    let value = id.split_once('_').map_or(id, |(_, rest)| rest);

    value.chars().map(String::from).collect::<Vec<_>>().join("/")
}
