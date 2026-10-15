pub fn credential_mask(secret: &str) -> String {
    let chars: Vec<_> = secret.chars().collect();
    let prefix = chars.len().saturating_sub(1).min(12);
    let suffix = chars.len().saturating_sub(prefix + 1).min(4);
    format!(
        "{}****{}",
        chars[..prefix].iter().collect::<String>(),
        chars[chars.len() - suffix..].iter().collect::<String>()
    )
}

/// Preserve the Provider display rule while hiding at least one Unicode scalar.
pub fn provider_credential_mask(secret: &str) -> String {
    let chars: Vec<_> = secret.chars().collect();
    let visible = chars.len().saturating_sub(1);
    let prefix = visible.div_ceil(2).min(4);
    let suffix = visible.saturating_sub(prefix).min(4);
    format!(
        "{}****{}",
        chars[..prefix].iter().collect::<String>(),
        chars[chars.len() - suffix..].iter().collect::<String>()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn short_credentials_always_hide_at_least_one_character() {
        for secret in [
            "",
            "x",
            "xy",
            "秘密",
            "1234567890123456",
            "12345678901234567890",
        ] {
            let mask = credential_mask(secret);
            let (prefix, suffix) = mask.split_once("****").unwrap();
            assert!(
                prefix.chars().count() + suffix.chars().count() < secret.chars().count()
                    || secret.is_empty()
            );
        }
        assert_eq!(
            credential_mask("12345678901234567890"),
            "123456789012****7890"
        );
    }

    #[test]
    fn provider_masks_preserve_the_existing_rule_without_revealing_short_secrets() {
        for secret in [
            "",
            "x",
            "xy",
            "xyz",
            "秘密",
            "秘密凭据",
            "abcdefgh",
            "abcdefghij",
        ] {
            let mask = provider_credential_mask(secret);
            let (prefix, suffix) = mask.split_once("****").unwrap();
            assert!(prefix.chars().count() <= 4 && suffix.chars().count() <= 4);
            assert!(
                secret.is_empty()
                    || prefix.chars().count() + suffix.chars().count() < secret.chars().count()
            );
        }
        assert_eq!(provider_credential_mask("abcdefghij"), "abcd****ghij");
        assert_eq!(provider_credential_mask("xyz"), "x****z");
        assert_eq!(provider_credential_mask("秘密"), "秘****");
    }
}
