#VC: writes nix files: many dynamic attributes in one set, and a wide static set with a few dynamic names evaluated often
import sys
folder = sys.argv[1]
for count in (2000, 4000, 8000, 16000):
    with open(f"{folder}/dynamic-{count}.nix", "w") as out:
        out.write("let p = \"p\"; s = {\n" + "".join(f"${{p + \"{i}\"}} = {i};\n" for i in range(count)) + "}; in builtins.length (builtins.attrNames s)\n")
for static_count in (10, 100, 1000):
    for dynamic_count in (0, 1, 2, 4):
        rounds = 40000000 // (static_count + 20)
        with open(f"{folder}/wide-{static_count}-{dynamic_count}.nix", "w") as out:
            body = "".join(f"a{i} = {i}; " for i in range(static_count))
            body += "".join(f"${{names.n{i}}} = {i}; " for i in range(dynamic_count))
            names = "".join(f"n{i} = \"m{i}\"; " for i in range(dynamic_count))
            out.write(f"let names = {{ {names}}}; make = x: builtins.seq {{ {body}}} x; in builtins.foldl' (a: b: make b) 0 (builtins.genList (x: x) {rounds})\n")
