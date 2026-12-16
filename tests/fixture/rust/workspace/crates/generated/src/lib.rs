//! Crate whose build script lists the files of its `data` directory.

include!(concat!(env!("OUT_DIR"), "/entries.rs"));

#[cfg(test)]
mod tests {
    #[test]
    fn lists_data_files() {
        assert_eq!(super::ENTRIES, ["alpha.txt", "beta.txt"]);
    }
}
