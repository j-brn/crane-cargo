//! The package of the workspace the flake does not offer.

/// The number of entries.
pub fn entries() -> u32 {
    0
}

#[cfg(test)]
mod tests {
    #[test]
    fn unlisted_has_no_entry() {
        assert_eq!(super::entries(), 0);
    }
}
