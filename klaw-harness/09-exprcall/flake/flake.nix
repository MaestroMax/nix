{
  outputs = { self }:
    let
      shared = (a: (b: (c: (d: d + 1) c) b) a) 1;
      descend = n: if n == 0 then shared else 0 + descend (n - 1);
      package = number: derivation { name = "p${toString number}"; system = "x86_64-linux"; builder = "/bin/sh"; };
    in {
      packages.x86_64-linux.z-deep = package (descend 9997);
      packages.x86_64-linux.b-shallow = package shared;
    };
}
