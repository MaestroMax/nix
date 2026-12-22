#!/usr/bin/env python3
#VC: usage: check.py NIX...   parser findings: merged "inherit (source)" clauses and spaces after an escaped newline
import os, subprocess, sys
cases = {
  "crash": ("{ x = { inherit ({ p = 1; }) p; }; x = { inherit ({ r = 3; s = 4; }) r s; }; }", '{"x":{"p":1,"r":3,"s":4}}'),
  "wrong value": ('{ x = { inherit ({ p = 1; }) p; }; x = { inherit ({ r = 3; s = 4; }) r s; inherit ({ r = "WRONG"; s = "WRONG"; t = "c"; }) t; }; }', '{"x":{"p":1,"r":3,"s":4,"t":"c"}}'),
  "same, one set": ('{ x = { inherit ({ p = 1; }) p; inherit ({ r = 3; s = 4; }) r s; inherit ({ r = "WRONG"; s = "WRONG"; t = "c"; }) t; }; }', '{"x":{"p":1,"r":3,"s":4,"t":"c"}}'),
  "one name each": ("{ x = { inherit ({ p = 1; }) p; }; x = { inherit ({ r = 3; }) r; inherit ({ s = 4; }) s; }; }", '{"x":{"p":1,"r":3,"s":4}}'),
  "nested path form": ("{ x = { inherit ({ p = 1; }) p; }; x.y = 2; x = { inherit ({ r = 3; s = 4; }) r s; }; }", '{"x":{"p":1,"r":3,"s":4,"y":2}}'),
  "escaped newline": ("''\n    a''\\n    b\n''", '"a\\n    b\\n"'),
  "interpolated newline": ("''\n    a${\"\\n\"}    b\n''", '"a\\n    b\\n"'),
}
for nix in sys.argv[1:]:
    print("==", subprocess.run([nix, "--version"], capture_output=True, text=True).stdout.strip())
    for name, (source, expected) in cases.items():
        run = subprocess.run([nix, "eval", "--extra-experimental-features", "nix-command", "--store", "dummy://", "--json", "--expr", source], capture_output=True, text=True, timeout=30)
        got = run.stdout.strip()
        print(f"  {name:22} exit {run.returncode:4}  {'as expected' if got == expected else 'DIFFERENT: ' + (got or run.stderr.strip()[-120:])}")
