//! The package at the root of the `services/api` workspace.

/// The status of an answer.
pub fn status() -> u32 {
    200
}

#[cfg(test)]
mod tests {
    #[test]
    fn api_answers() {
        assert_eq!(super::status(), 200);
    }
}
