//! PlayStation save structures: PARAM.SFO, keystone, sealed key, PFS images.

pub mod keystone;
pub mod pfs;
pub mod sealedkey;
pub mod sfo;

/// A save directory name the console accepts: letters, digits, `-`, `.`,
/// `@` (the SDK's set), at most 31 characters. `_` is left out on purpose: a
/// PS4 refused it in a measured run (AnyPS5's debt notes).
pub fn valid_dir_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 31 && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'@')) && name != "." && name != ".."
}

/// A save directory name made from any container name: other characters
/// become `-`, cut to 31, upper case kept.
pub fn dir_name_for(name: &str) -> String {
    let mut s: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '.' || c == '@' { c } else { '-' }).collect();
    s = s.trim_matches('.').to_string();
    if s.len() > 31 {
        s.truncate(31);
    }
    if s.is_empty() {
        s = "SAVEDATA00".into();
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dir_names() {
        assert!(valid_dir_name("SAVEDATA00") && valid_dir_name("auto-1.save@x"));
        assert!(!valid_dir_name("a_b") && !valid_dir_name("a/b") && !valid_dir_name(&"x".repeat(32)));
        assert_eq!(dir_name_for("profile/settings"), "profile-settings");
        assert_eq!(dir_name_for("SLOT0"), "SLOT0");
        assert_eq!(dir_name_for("..."), "SAVEDATA00");
        assert!(valid_dir_name(&dir_name_for(&"ü".repeat(40))));
    }
}
