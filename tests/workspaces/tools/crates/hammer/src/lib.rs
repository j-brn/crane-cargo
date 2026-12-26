//! The member of the `tools` workspace.

/// The number of strikes.
pub fn strikes() -> u32 {
    3
}

#[cfg(test)]
mod tests {
    #[test]
    fn hammer_strikes() {
        assert_eq!(super::strikes(), 3);
    }
}
