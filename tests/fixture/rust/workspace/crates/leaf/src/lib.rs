//! Leaf crate of the fixture workspace.

pub mod extra;

/// Adds one to `value`.
///
/// ```
/// assert_eq!(leaf::increment(1), 2);
/// ```
pub fn increment(value: u32) -> u32 {
    value + 1
}

#[cfg(test)]
mod tests {
    #[test]
    fn increments() {
        assert_eq!(super::increment(2), 3);
    }
}
