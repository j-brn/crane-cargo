# The generated crate's data deletion: `deletion` removes beta.txt alone, `consistent` also updates
# the list its test expects. `dataList` is the list's literal as a sed pattern.
let
  deletion = "rm crates/generated/data/beta.txt";
  dataList = ''\["alpha.txt", "beta.txt"\]'';
in
{
  inherit deletion dataList;
  consistent = ''
    ${deletion}
    sed -i 's/${dataList}/["alpha.txt"]/' crates/generated/src/lib.rs
  '';
}
