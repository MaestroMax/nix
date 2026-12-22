import glob, os, re, subprocess, sys, tempfile, time

work = sys.argv[1]
builds = {"new": sys.argv[2], "release": sys.argv[3]}


#VC: write exact bytes to a file, evaluate it, return a short description of the result
def evaluate(binary, source, *flags):
    path = os.path.join(work, "input.nix")
    with open(path, "wb") as file:
        file.write(source)
    process = subprocess.run([binary, "eval", *flags, "-f", path], capture_output=True, timeout=60)
    text = re.sub(rb"\x1b\[[0-9;]*m", b"", process.stdout + process.stderr).decode("utf8", "backslashreplace")
    if process.returncode == 0:
        return "value " + repr(process.stdout.strip().decode("utf8", "backslashreplace"))
    message = re.findall(r"error: +(\S.*)", text)[-1:]
    position = re.findall(r"input\.nix:(\d+:\d+)", text)[:1]
    return f"error {message} at {position}"


cases = [
    ("NUL in string, plain", b'"a\x00b"'),
    ("NUL in string, after backslash", b'"a\\\x00b"'),
    ("NUL between tokens", b"1 \x00 this is ) garbage"),
    ("path at end of file (expect 1:12)", b"{ a = ./foo"),
    ("trailing slash path (expect 1:9)", b"[ 1 ./a/"),
    ("small float literal", b"1.0e-310"),
    ("same value, computed", b"1.0e-200*1.0e-110"),
    ("indented string, LF", b"''\n  foo\n  bar\n''"),
    ("indented string, CRLF", b"''\r\n  foo\r\n  bar\r\n''"),
    ("backslash newline, CRLF", b'"x\\\r\ny"'),
]
for title, source in cases:
    results = {name: evaluate(binary, source) for name, binary in builds.items()}
    same = "same in release" if results["new"] == results["release"] else f"RELEASE DIFFERS: {results['release']}"
    print(f"{title:36} {results['new']}   [{same}]")

#VC: does the NUL reach the derivation on disk
store = tempfile.mkdtemp(dir=work)
source = b'derivation { name = "n"; system = "x"; builder = "/b"; value = "a\\\x00b"; }'
with open(os.path.join(work, "derivation.nix"), "wb") as file:
    file.write(source)
subprocess.run([builds["new"], "eval", "--store", store, "-f", os.path.join(work, "derivation.nix"), "drvPath"],
               capture_output=True, timeout=60)
for path in glob.glob(store + "/nix/store/*.drv"):
    content = open(path, "rb").read()
    print("NUL byte in .drv on disk:", b"a\x00b" in content)

#VC: lexing time for one long run without spaces, compared with the same run with spaces
for name, binary in builds.items():
    for count in (5000, 10000, 20000):
        times = []
        for joiner in (b"+", b" + "):
            path = os.path.join(work, "long.nix")
            with open(path, "wb") as file:
                file.write(b"x: " + joiner.join([b"1"] * count))
            start = time.perf_counter()
            subprocess.run([binary, "eval", "-f", path], capture_output=True, timeout=60)
            times.append(time.perf_counter() - start)
        print(f"{name:8} {count:6} terms: without spaces {times[0]:.2f}s, with spaces {times[1]:.2f}s")
