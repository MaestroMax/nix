let
  x = throw "boom";
  a = builtins.addErrorContext "CONTEXT-A" x;
  b = builtins.addErrorContext "CONTEXT-B" x;
in
b
