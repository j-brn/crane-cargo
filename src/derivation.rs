//! A store derivation path that has been checked.

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};

const STORE_DIR: &str = "/nix/store/";
const STORE_HASH_LEN: usize = 32;

/// A store derivation path: `/nix/store/<hash>-<name>.drv`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String")]
pub(crate) struct Derivation(String);

#[cfg(test)]
impl Derivation {
    /// A derivation named `name` whose hash repeats `digit`.
    pub(crate) fn repeating(digit: char, name: &str) -> Self {
        Self(format!(
            "{STORE_DIR}{}-{name}.drv",
            digit.to_string().repeat(STORE_HASH_LEN)
        ))
    }
}

impl Derivation {
    /// The derivation path as text.
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }

    /// The path without the store directory: `<hash>-<name>.drv`.
    pub(crate) fn file_name(&self) -> &str {
        self.0
            .strip_prefix(STORE_DIR)
            .expect("a derivation path starts with the store directory")
    }

    /// The name of the derivation, without hash and `.drv`.
    pub(crate) fn name(&self) -> &str {
        Self::name_in(&self.0)
            .and_then(|rest| rest.strip_suffix(".drv"))
            .expect("a derivation path ends in -<name>.drv")
    }

    /// What follows the hash in the store path `path`: the name of an output, or
    /// `<name>.drv`.
    pub(crate) fn name_in(path: &str) -> Option<&str> {
        path.strip_prefix(STORE_DIR)?.get(STORE_HASH_LEN + 1..)
    }
}

impl TryFrom<String> for Derivation {
    type Error = anyhow::Error;

    /// Accepts `text` only when it is `/nix/store/<32 lowercase letters or digits>-<name>.drv`.
    fn try_from(text: String) -> Result<Self> {
        let valid = text
            .strip_prefix(STORE_DIR)
            .and_then(|rest| rest.split_at_checked(STORE_HASH_LEN))
            .and_then(|(hash, name)| {
                let name = name.strip_prefix('-')?.strip_suffix(".drv")?;

                Some(
                    hash.chars()
                        .all(|c| c.is_ascii_digit() || c.is_ascii_lowercase())
                        && !name.is_empty()
                        && !name.contains('/'),
                )
            })
            .unwrap_or(false);

        if !valid {
            bail!("not a derivation path: {text:?}");
        }

        Ok(Self(text))
    }
}

#[cfg(test)]
mod tests {
    use super::Derivation;

    #[test]
    fn derivation_paths_are_checked_strictly() {
        let hash = "a".repeat(32);
        let accepts = |text: &str| Derivation::try_from(text.to_owned()).is_ok();

        assert!(accepts(&format!("/nix/store/{hash}-x.drv")));
        assert!(!accepts(&format!("/nix/store/{hash}-x")));
        assert!(!accepts(&format!("/nix/store/{hash}-.drv")));
        assert!(!accepts(&format!("/nix/store/{hash}-a/b.drv")));
        assert!(!accepts(&format!("/nix/store/{}-x.drv", "A".repeat(32))));
        assert!(!accepts(&format!("/nix/store/{}-x.drv", "a".repeat(31))));
        assert!(!accepts(&format!("/tmp/{hash}-x.drv")));
        assert!(!accepts("é"));
    }
}
