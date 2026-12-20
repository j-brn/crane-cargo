//! Binary crate of the fixture workspace.

mod linked;

use std::{env, process};

const GREETING: &str = include_str!("../../../../shared/greeting.txt");
const WORDS: &[&str] = macros::words!();

fn main() {
    println!(
        "{} {} {:?} {:?} {}",
        GREETING.trim(),
        leaf::increment(1),
        generated::ENTRIES,
        WORDS,
        linked::NAME
    );

    let arguments: Vec<String> = env::args().skip(1).collect();
    println!("arguments: {arguments:?}");

    for name in [
        "CARGO",
        "CARGO_MANIFEST_DIR",
        "CARGO_PKG_NAME",
        "CARGO_PKG_VERSION",
        "CARGO_BIN_NAME",
    ] {
        match env::var_os(name) {
            Some(value) => println!("{name}={}", value.to_string_lossy()),
            None => println!("{name} unset"),
        }
    }

    let exit_code = arguments
        .iter()
        .find_map(|argument| argument.strip_prefix("exit=")?.parse::<i32>().ok());

    if let Some(code) = exit_code {
        process::exit(code);
    }
}

#[cfg(test)]
mod tests {
    use std::{fs, io};

    #[test]
    fn greeting_comes_from_outside_the_workspace() {
        assert_eq!(super::GREETING, "hello from outside the workspace\n");
    }

    #[test]
    fn words_come_from_the_macro() {
        assert_eq!(super::WORDS, ["apple", "pear"]);
    }

    #[test]
    fn linked_module_is_compiled() {
        assert_eq!(super::linked::NAME, "plain");
    }

    #[test]
    fn runtime_fixture_is_readable() -> io::Result<()> {
        let input = fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/input.txt"))?;
        assert_eq!(input, "runtime input\n");
        Ok(())
    }
}
