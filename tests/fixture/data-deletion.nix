# The generated crate's data deletion: `deletion` removes beta.txt alone, `consistent` also updates
# the list its test expects.
let
  deletion = "rm crates/generated/data/beta.txt";
in
{
  inherit deletion;
  consistent = ''
    ${deletion}
    sed -i 's/\["alpha.txt", "beta.txt"\]/["alpha.txt"]/' crates/generated/src/lib.rs
  '';
}
