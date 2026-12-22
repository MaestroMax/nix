let names = { }; make = x: builtins.seq { a0 = 0; a1 = 1; a2 = 2; a3 = 3; a4 = 4; a5 = 5; a6 = 6; a7 = 7; a8 = 8; a9 = 9; } x; in builtins.foldl' (a: b: make b) 0 (builtins.genList (x: x) 1333333)
