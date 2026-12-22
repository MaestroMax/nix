#VC: the fixed derivation is only known after a producer ran, so its request for stamp comes late
{ log ? "/dev/shm/r/buildlog" }:
let base = import ./twice.nix { inherit log; };
  make = args: derivation ({ system = "x86_64-linux"; builder = "/bin/sh"; args = [ "-c" ''eval "$cmd"'' ]; } // args);
in rec {
  producer = make { name = "fixed.drv"; __contentAddressed = true; outputHashMode = "text"; outputHashAlgo = "sha256";
    cmd = "i=0; while [ $i -lt 300000 ]; do i=$((i+1)); done; read -r line < ${builtins.unsafeDiscardOutputDependency base.fixed.drvPath}; printf '%s' \"$line\" > $out"; };
  top = make { name = "top"; __impure = true; cmd = "read -r l < ${base.stamp}; read -r f < ${builtins.outputOf producer.outPath "out"}; echo \"top saw $l\" >> ${log}; echo $l > $out"; };
}
