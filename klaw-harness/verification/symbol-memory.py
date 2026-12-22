import json, os, resource, subprocess, sys, tempfile

#VC: peak memory and symbol count for one million misses, against the same loop without a lookup
bodies = {
    "string only": "builtins.stringLength (toString i) > 0",
    "{ } ? ${name}": "{ } ? ${toString i}",
    "hasAttr name { }": "builtins.hasAttr (toString i) { }",
    "{ }.${name} or 0": "({ }.${toString i} or 0) == 0",
    "removeAttrs { } [ name ]": "removeAttrs { } [ (toString i) ] == { }",
}
runner = "import resource,subprocess,sys;subprocess.run(sys.argv[1:],check=True,stdout=subprocess.DEVNULL);print(resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss//1024)"
for name, binary in (("new", sys.argv[1]), ("release", sys.argv[2])):
    for label, body in bodies.items():
        expression = f"builtins.foldl' (n: i: if {body} then n + 1 else n) 0 (builtins.genList (i: i) 1000000)"
        statistics = tempfile.mktemp()
        environment = dict(os.environ, NIX_SHOW_STATS="1", NIX_SHOW_STATS_PATH=statistics)
        peak = subprocess.check_output([sys.executable, "-c", runner, binary, "eval", "--expr", expression], text=True, env=environment)
        symbols = json.load(open(statistics))["symbols"]["number"]
        print(f"{name:8} {label:26} peak {peak.strip():>4} MB  symbols {symbols:>8}")
