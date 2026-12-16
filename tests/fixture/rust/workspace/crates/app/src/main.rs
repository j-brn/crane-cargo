//! Binary crate of the fixture workspace.

mod linked;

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
