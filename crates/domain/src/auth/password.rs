use unicode_normalization::UnicodeNormalization;
use zeroize::Zeroizing;

pub(super) const PASSWORD_MIN_CODE_POINTS: usize = 15;
pub(super) const PASSWORD_MAX_CODE_POINTS: usize = 128;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PasswordPolicyError {
    TooShort,
    TooLong,
}

pub fn normalize_password(input: &str) -> Result<Zeroizing<String>, PasswordPolicyError> {
    let normalized = Zeroizing::new(input.nfc().collect::<String>());
    let code_points = normalized.chars().count();
    if code_points < PASSWORD_MIN_CODE_POINTS {
        return Err(PasswordPolicyError::TooShort);
    }
    if code_points > PASSWORD_MAX_CODE_POINTS {
        return Err(PasswordPolicyError::TooLong);
    }
    Ok(normalized)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repeated(character: char, count: usize) -> String {
        std::iter::repeat_n(character, count).collect()
    }

    #[test]
    fn manager_password_policy_uses_nfc_unicode_code_points_without_trimming() {
        assert_eq!(
            normalize_password(&repeated('a', 14)),
            Err(PasswordPolicyError::TooShort)
        );
        assert!(normalize_password(&repeated('界', 15)).is_ok());
        assert!(normalize_password(&repeated('界', 128)).is_ok());
        assert_eq!(
            normalize_password(&repeated('界', 129)),
            Err(PasswordPolicyError::TooLong)
        );

        let decomposed = format!("{}e\u{301}", repeated('a', 14));
        let composed = format!("{}é", repeated('a', 14));
        assert_eq!(
            normalize_password(&decomposed).expect("decomposed value should normalize"),
            normalize_password(&composed).expect("composed value should normalize")
        );
        assert!(normalize_password("               ").is_ok());
        assert!(normalize_password("  password with spaces  ").is_ok());
    }
}
