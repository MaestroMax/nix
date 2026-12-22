{ log ? "/dev/shm/r/buildlog" }:
let make = name: extra: derivation ({ inherit name; system = "x86_64-linux"; builder = "/bin/sh"; args = [ "-c" "echo ${name} >> ${log}; echo x > $out" ]; } // extra);
in rec { first = make "first" {}; second = make "second" {}; third = make "third" {}; }
