//! Proc macro that reads a file of the calling crate, which cargo does not track.

use std::{env, fs, path::Path};

use proc_macro::TokenStream;

/// Expands to the lines of `words.txt` in the calling crate as a `&[&str]`.
#[proc_macro]
pub fn words(_input: TokenStream) -> TokenStream {
    let expansion = env::var("CARGO_MANIFEST_DIR")
        .map_err(|error| error.to_string())
        .and_then(|dir| {
            fs::read_to_string(Path::new(&dir).join("words.txt")).map_err(|error| error.to_string())
        })
        .map_or_else(
            |error| format!("compile_error!({error:?})"),
            |text| slice_literal(&text),
        );

    expansion
        .parse()
        .expect("the expansion is a string or slice literal")
}

fn slice_literal(text: &str) -> String {
    format!("&{:?}", text.lines().collect::<Vec<_>>())
}

#[cfg(test)]
mod tests {
    #[test]
    fn renders_lines_as_slice() {
        assert_eq!(
            super::slice_literal("apple\npear\n"),
            r#"&["apple", "pear"]"#
        );
    }
}
