let
  x = throw "boom";
  a = builtins.addErrorContext "CONTEXT-A" x;
  b = builtins.addErrorContext "CONTEXT-B" x;
in
builtins.seq (builtins.tryEval a) b
