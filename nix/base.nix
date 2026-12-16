# The base a run inherits.
{
  /**
    Chooses the base of a run: the dependency base `treeDeps` of the working
    tree, or the workspace base `candidate`.
  */
  chooseBase =
    { treeDeps, candidate }:
    if candidate == null then
      {
        artifacts = treeDeps;
        notes = [ ];
      }
    else
      throw "crane-cargo: a workspace base is not implemented";
}
