use std::collections::BTreeMap;

use fancy_regex::Regex;

use crate::enums::{MailboxWatcherRuleField, MailboxWatcherRuleOperator};
use crate::models::{MailboxEmail, MailboxWatcherRule};

/// Rules of the same group must all match, any group may match, and no rules match everything.
pub fn evaluate(rules: &[MailboxWatcherRule], email: &MailboxEmail) -> bool {
    if rules.is_empty() {
        return true;
    }

    let mut groups: BTreeMap<i32, Vec<&MailboxWatcherRule>> = BTreeMap::new();
    for rule in rules {
        groups.entry(rule.rule_group).or_default().push(rule);
    }

    groups
        .values()
        .any(|group| group.iter().all(|rule| evaluate_rule(rule, email)))
}

/// The value an extraction expression finds in the email: the first capture group of a regex,
/// or the first node an XPath `selector` selects.
pub fn extract_parsed_value(expression: &str, email: &MailboxEmail, mode: &str) -> Option<String> {
    if mode == "selector" {
        return extract_with_xpath(expression, email);
    }

    let body = body(email);
    let pattern = php_pattern(expression)?;
    let captures = pattern.captures(&body).ok()??;
    if pattern.captures_len() > 1 {
        if let Some(group) = captures.get(1) {
            return Some(group.as_str().to_owned());
        }
        if (2..captures.len()).any(|index| captures.get(index).is_some()) {
            return Some(String::new());
        }
    }

    captures.get(0).map(|matched| matched.as_str().to_owned())
}

fn evaluate_rule(rule: &MailboxWatcherRule, email: &MailboxEmail) -> bool {
    match rule.field {
        MailboxWatcherRuleField::HasAttachments => {
            let has = email.raw_size > 0 && email.html_body.as_deref().unwrap_or_default().contains("attachment");

            has == (rule.value.to_lowercase() == "true")
        }
        MailboxWatcherRuleField::Size => {
            let threshold = php_int(&rule.value);

            match rule.operator {
                MailboxWatcherRuleOperator::GreaterThan => email.raw_size > threshold,
                MailboxWatcherRuleOperator::LessThan => email.raw_size < threshold,
                _ => false,
            }
        }
        field => apply_operator(rule.operator, &field_value(field, email), &rule.value),
    }
}

fn field_value(field: MailboxWatcherRuleField, email: &MailboxEmail) -> String {
    match field {
        MailboxWatcherRuleField::Subject => email.subject.clone().unwrap_or_default(),
        MailboxWatcherRuleField::From => email.from_address.clone(),
        MailboxWatcherRuleField::To => email.to_address.clone(),
        MailboxWatcherRuleField::Body => body(email),
        _ => String::new(),
    }
}

fn apply_operator(operator: MailboxWatcherRuleOperator, field_value: &str, rule_value: &str) -> bool {
    match operator {
        MailboxWatcherRuleOperator::Contains => field_value.to_lowercase().contains(&rule_value.to_lowercase()),
        MailboxWatcherRuleOperator::NotContains => !field_value.to_lowercase().contains(&rule_value.to_lowercase()),
        MailboxWatcherRuleOperator::Equals => field_value.to_lowercase() == rule_value.to_lowercase(),
        MailboxWatcherRuleOperator::Regex => {
            php_pattern(rule_value).is_some_and(|pattern| pattern.is_match(field_value).unwrap_or(false))
        }
        _ => false,
    }
}

/// The text body, or the HTML body when the text body is empty.
fn body(email: &MailboxEmail) -> String {
    match email.text_body.as_deref() {
        Some(text) if !text.is_empty() && text != "0" => text.to_owned(),
        _ => email.html_body.clone().unwrap_or_default(),
    }
}

fn extract_with_xpath(xpath: &str, email: &MailboxEmail) -> Option<String> {
    let html = email
        .html_body
        .as_deref()
        .or(email.text_body.as_deref())
        .unwrap_or_default();
    if html.is_empty() {
        return None;
    }

    let package = sxd_html::parse_html(html);
    let document = package.as_document();
    match sxd_xpath::evaluate_xpath(&document, xpath).ok()? {
        sxd_xpath::Value::Nodeset(nodes) => nodes.document_order_first().map(|node| node.string_value()),
        _ => None,
    }
}

/// Compiles a rule value the way it behaves between `/` delimiters with the `u` modifier: an
/// unescaped `/` ends the pattern early and makes it invalid.
fn php_pattern(value: &str) -> Option<Regex> {
    let mut escaped = false;
    for character in value.chars() {
        match character {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '/' => return None,
            _ => {}
        }
    }
    if escaped {
        return None;
    }

    Regex::new(value).ok()
}

fn php_int(value: &str) -> i64 {
    let trimmed = value.trim_start();
    let end = trimmed
        .char_indices()
        .find(|&(index, character)| !(character.is_ascii_digit() || (index == 0 && matches!(character, '-' | '+'))))
        .map_or(trimmed.len(), |(index, _)| index);

    trimmed[..end].parse().unwrap_or(0)
}
