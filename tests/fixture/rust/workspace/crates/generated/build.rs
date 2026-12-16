use std::{env, fs, io, path::Path};

fn main() -> io::Result<()> {
    println!("cargo:rerun-if-changed=data");

    let mut entries = fs::read_dir("data")?
        .map(|entry| Ok(entry?.file_name().to_string_lossy().into_owned()))
        .collect::<io::Result<Vec<String>>>()?;
    entries.sort();

    let out_dir = env::var_os("OUT_DIR").ok_or_else(|| io::Error::other("OUT_DIR is not set"))?;
    fs::write(
        Path::new(&out_dir).join("entries.rs"),
        format!("/// Names of the files in `data`.\npub const ENTRIES: &[&str] = &{entries:?};\n"),
    )
}
