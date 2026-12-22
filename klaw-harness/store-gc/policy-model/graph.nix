let
  source = builtins.toFile "source" "source text";
  make = name: extra: derivation ({ inherit name source; system = "x86_64-linux"; builder = "/bin/sh"; } // extra);
  fixed = label: derivation { name = "fixed"; inherit label; system = "x86_64-linux"; builder = "/bin/sh"; outputHashMode = "flat"; outputHashAlgo = "sha256"; outputHash = builtins.hashString "sha256" "fixed"; };
in rec {
  one = make "one" { };
  two = make "two" { input = one; };
  fixedA = fixed "a";
  fixedB = fixed "b";
  floating = derivation { name = "floating"; system = "x86_64-linux"; builder = "/bin/sh"; __contentAddressed = true; outputHashMode = "recursive"; outputHashAlgo = "sha256"; };
}
