#!/usr/bin/env python3
#VC: usage: count_statements.py WORK [--keep FILE]
#VC: runs the profiling workload once with NIX_DEBUG_SQLITE_TRACES=1 and counts the statements SQLite really executed
import argparse, collections, json, os, pathlib, re, subprocess, sys, tempfile

parser = argparse.ArgumentParser()
parser.add_argument("work")
parser.add_argument("--keep", help="also write the raw trace to this file")
arguments = parser.parse_args()

harness = pathlib.Path(__file__).resolve().parent.parent
locked = json.loads((harness.parent / "flake.lock").read_text())["nodes"]["nixpkgs"]["locked"]
expression = f"(builtins.fetchTree (builtins.fromJSON ''{json.dumps(locked)}'')).outPath"
nixpkgs = subprocess.check_output(["nix", "eval", "--raw", "--impure", "--expr", expression], text=True)
stores = pathlib.Path(arguments.work) / "stores"
stores.mkdir(exist_ok=True)
link = pathlib.Path(arguments.work) / "nix-instantiate"
if not link.is_symlink():
    link.symlink_to(pathlib.Path(arguments.work).resolve() / "build/src/nix/nix")
store = tempfile.mkdtemp(dir=stores)
command = [str(link), "--store", store, "--option", "substitute", "false", f"{nixpkgs}/nixos", "-A", "system",
           "-I", f"nixos-config={harness}/profile/configuration.nix", "-I", f"nixpkgs={nixpkgs}"]
result = subprocess.run(command, check=True, text=True, capture_output=True,
                        env=os.environ | {"NIX_DEBUG_SQLITE_TRACES": "1"})
if arguments.keep:
    pathlib.Path(arguments.keep).write_text(result.stderr)


#VC: replace every literal, so that executions of the same prepared statement compare equal
def shape(statement):
    statement = re.sub(r"'(?:[^']|'')*'", "?", statement)
    statement = re.sub(r"\b\d+\b|\bNULL\b", "?", statement)
    return re.sub(r"\s+", " ", statement).strip()


statements = re.findall(r"SQL<\[(.*?)\]>", result.stderr, re.S)
counts = collections.Counter(shape(statement) for statement in statements)
registered = sum(count for text, count in counts.items() if text.startswith("insert into ValidPaths"))
print("store", store)
print("derivation", result.stdout.strip())
print("statements", len(statements), " paths registered", registered)
for text, count in counts.most_common(40):
    print(f"{count:8} {count / max(registered, 1):7.2f} per path  {text[:130]}")
