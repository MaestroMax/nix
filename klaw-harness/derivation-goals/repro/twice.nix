#VC: top needs the impure derivation directly and through a fixed-output one; the impure output says which run made it
{ log ? "/dev/shm/r/buildlog" }:
let make = args: derivation ({ system = "x86_64-linux"; builder = "/bin/sh"; args = [ "-c" ''eval "$cmd"'' ]; } // args);
in rec {
  stamp = make { name = "stamp"; __impure = true; cmd = "echo stamp >> ${log}; count=0; while read -r l; do [ \"$l\" = stamp ] && count=$((count+1)); done < ${log}; echo run$count > $out"; };
  fixed = make { name = "fixed"; outputHashMode = "flat"; outputHashAlgo = "sha256"; outputHash = builtins.hashString "sha256" "fixed\n"; cmd = "read -r l < ${stamp}; echo \"fixed saw $l\" >> ${log}; echo fixed > $out"; };
  top = make { name = "top"; __impure = true; cmd = "read -r l < ${stamp}; read -r f < ${fixed}; echo \"top saw $l\" >> ${log}; echo $l > $out"; };
}
