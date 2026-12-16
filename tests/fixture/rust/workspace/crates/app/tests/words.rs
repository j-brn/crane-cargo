//! Integration test that reads the word list the macro also reads.

#[test]
fn words_file_is_not_empty() {
    assert!(!include_str!("../words.txt").is_empty());
}
