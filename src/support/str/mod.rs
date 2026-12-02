use std::collections::HashMap;
use std::sync::LazyLock;

/// The English transliteration table of `voku/portable-ascii`, which Laravel's `Str::ascii` uses.
static ASCII_EN: LazyLock<HashMap<&'static str, &'static str>> = LazyLock::new(|| {
    include_str!("ascii_en.tsv")
        .lines()
        .filter_map(|line| line.split_once('\t'))
        .collect()
});

const LONGEST_KEY: usize = 5;

/// `Str::slug($value)`: the English ASCII transliteration, lowercased, with runs of anything
/// but letters and digits turned into single dashes.
pub fn slug(value: &str) -> String {
    let ascii = ascii(value).replace('_', "-").replace('@', "-at-").to_lowercase();
    let kept: String = ascii
        .chars()
        .filter(|char| *char == '-' || char.is_ascii_alphanumeric() || is_pcre_space(*char))
        .collect();

    let mut slug = String::with_capacity(kept.len());
    let mut separates = false;
    for char in kept.chars() {
        if char == '-' || is_pcre_space(char) {
            separates = true;
        } else {
            if separates && !slug.is_empty() {
                slug.push('-');
            }
            slug.push(char);
            separates = false;
        }
    }

    slug
}

/// `Str::ascii($value)`: known characters become their closest ASCII text, the rest is removed.
pub fn ascii(value: &str) -> String {
    if value.chars().all(is_printable_ascii) {
        return value.to_owned();
    }

    let chars: Vec<char> = value.chars().collect();
    let mut replaced = String::with_capacity(value.len());
    let mut index = 0;
    while index < chars.len() {
        let matched = (1..=LONGEST_KEY.min(chars.len() - index)).rev().find_map(|length| {
            let candidate: String = chars[index..index + length].iter().collect();
            ASCII_EN
                .get(candidate.as_str())
                .map(|replacement| (length, *replacement))
        });
        match matched {
            Some((length, replacement)) => {
                replaced.push_str(replacement);
                index += length;
            }
            None => {
                replaced.push(chars[index]);
                index += 1;
            }
        }
    }
    if replaced.chars().all(is_printable_ascii) {
        return replaced;
    }

    replaced
        .replace("\r\n", " ")
        .replace(['\n', '\r', '\t'], " ")
        .chars()
        .filter(|char| matches!(char, '\x09' | '\x10' | '\x13' | '\x0A' | '\x0D' | '\x20'..='\x7E'))
        .collect()
}

fn is_printable_ascii(char: char) -> bool {
    matches!(char, '\x20'..='\x7E')
}

fn is_pcre_space(char: char) -> bool {
    matches!(char, ' ' | '\t' | '\n' | '\x0B' | '\x0C' | '\r')
}
