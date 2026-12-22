#VC: producer copies hello.drv to its output; wrapper depends on the output of that produced derivation
{ log ? "/dev/shm/r/buildlog" }:
rec {
  hello = derivation { name = "hello"; system = "x86_64-linux"; builder = "/bin/sh"; args = [ "-c" "echo hello >> ${log}; echo hi > $out" ]; };
  producer = derivation { name = "hello.drv"; system = "x86_64-linux"; builder = "/bin/sh";
    args = [ "-c" "echo producer >> ${log}; read -r line < ${builtins.unsafeDiscardOutputDependency hello.drvPath}; printf '%s' \"$line\" > $out" ];
    __contentAddressed = true; outputHashMode = "text"; outputHashAlgo = "sha256"; };
  wrapper = derivation { name = "wrapper"; system = "x86_64-linux"; builder = "/bin/sh";
    args = [ "-c" "echo wrapper >> ${log}; read -r line < ${builtins.outputOf producer.outPath "out"}; echo wrapped $line > $out" ]; };
}
