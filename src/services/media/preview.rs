const INLINE_MIME_TYPES: [&str; 11] = [
    "image/jpeg",
    "image/png",
    "image/gif",
    "image/webp",
    "audio/mpeg",
    "audio/ogg",
    "audio/wav",
    "video/mp4",
    "video/webm",
    "application/pdf",
    "text/plain",
];

/// Whether browsers may display the file inline instead of downloading it.
pub fn supports_inline(mime_type: Option<&str>) -> bool {
    mime_type.is_some_and(|mime_type| INLINE_MIME_TYPES.contains(&mime_type))
}
