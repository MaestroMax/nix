#VC: a <- b <- c, a has two outputs; kinds chosen by arguments
{ log ? "/dev/shm/r/buildlog", salt ? "", random ? false, bad ? "" }:
let
  shellPath = "/bin/sh";
  make = { ca ? false, ... } @ args: derivation ({
    system = "x86_64-linux"; builder = shellPath; inherit salt;
    args = [ "-c" ''eval "$cmd"'' ];
  } // (if ca then { __contentAddressed = true; outputHashMode = "recursive"; outputHashAlgo = "sha256"; } else {}) // removeAttrs args [ "ca" ]);
in rec {
  a = make { ca = true; name = "a"; outputs = [ "out" "dev" ]; cmd = "echo a >> ${log}; echo aout > $out; echo adev > $dev"; };
  b = make { ca = true; name = "b"; cmd = "echo b >> ${log}; echo b ${a} > $out"; };
  c = make { ca = true; name = "c"; outputs = [ "out" "dev" ]; cmd = "echo c >> ${log}; echo cout ${b} > $out; echo cdev > $dev"; };
  ia = make { name = "ia"; cmd = "echo ia >> ${log}; echo ia > $out"; };
  deferred = make { name = "deferred"; cmd = "echo deferred >> ${log}; echo d ${a} > $out"; };
}
