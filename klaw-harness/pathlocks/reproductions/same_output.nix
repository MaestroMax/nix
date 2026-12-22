{ fixedName, hash }:
let
  common = { system = builtins.currentSystem; builder = "/bin/sh"; PATH = "/bin:/usr/bin"; outputHashMode = "recursive"; outputHashAlgo = "sha256"; };
in
[
  (derivation (common // { name = "same"; __contentAddressed = true; args = [ "-c" "sleep 1; echo content > $out" ]; }))
  (derivation (common // { name = fixedName; outputHash = hash; args = [ "-c" "sleep 4; echo content > $out" ]; }))
]
