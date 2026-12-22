import re, resource, signal, subprocess, sys

builds = {"new": sys.argv[1], "release": sys.argv[2]}


#VC: evaluate with the debugger, feed it commands, return how it ended and the interesting output lines
def debug(binary, expression, commands, *flags):
    process = subprocess.run([binary, "eval", "--debugger", *flags, "--expr", expression], input=commands, text=True,
                             capture_output=True, timeout=40)
    text = re.sub(r"\x1b\[[0-9;?]*[a-zA-Z]", "", process.stdout + process.stderr)
    ending = signal.Signals(-process.returncode).name if process.returncode < 0 else f"exit {process.returncode}"
    lines = [line.strip() for line in text.splitlines() if line.strip()]
    return ending, lines


cases = [
    ("1a wrong scope, expect 11", "with { }; let p = 11; in nosuchname", "p\n:q\n"),
    ("1b crash, expect 12", "with { }; let p = 11; q = 12; in nosuchname", "q\n:q\n"),
    ("2a with 1, break", "with 1; builtins.break 0", ":env\n:q\n"),
    ("2b well-typed, :env", "map (a: with a; builtins.break 1) (map (x: {y=x;}) [1])", ":env\n:q\n"),
    ("3 shadowing, expect 1", "let a = 1; in with { a = 2; c = 3; }; builtins.seq c (builtins.break a)", "a\n:q\n"),
]
for title, expression, commands in cases:
    for name, binary in builds.items():
        ending, lines = debug(binary, expression, commands)
        print(f"{title:28} {name:8} {ending:8} | {' / '.join(lines[-3:])[:150]}")

#VC: peak memory of 300,000 caught errors, in a fresh child each time
leak = "builtins.foldl' (n: x: builtins.seq (builtins.tryEval ({}{})).success n) 0 (builtins.genList (x: x) 300000)"
measure = "import resource,subprocess,sys;subprocess.run(sys.argv[1:],check=True,stdout=subprocess.DEVNULL);print(resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss//1024)"
for name, binary in builds.items():
    for label, body in (("assert false", "(assert false; 0)"), ('throw ""', '(throw "")')):
        expression = leak.replace("({}{})", body)
        peak = subprocess.check_output([sys.executable, "-c", measure, binary, "eval", "--expr", expression], text=True)
        print(f"memory {name:8} 300,000 x {label:13} peak {peak.strip()} MB")
