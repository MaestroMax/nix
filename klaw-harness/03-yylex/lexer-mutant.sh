#!/usr/bin/env bash
#VC: usage: lexer-mutant.sh <mutated lexer.l> <output.so> [extra compiler flags]
#VC: runs flex and compiles the scanner into a shared object that LD_PRELOAD puts in front of the shipped yylex
S=/tmp/claude-0/s/371169611920/scratchpad
lexer=$(realpath "$1"); output=$(realpath -m "$2"); shift 2
exec $S/harness/kx python3 - "$lexer" "$output" "$@" <<'P'
import json, os, shlex, subprocess, sys, tempfile
lexer, output, extra = sys.argv[1], sys.argv[2], sys.argv[3:]
build = "/tmp/claude-0/s/371169611920/scratchpad/build"
entry = next(e for e in json.load(open(f"{build}/compile_commands.json")) if e["file"].endswith("lexer-tab.cc"))
words, keep, skip = shlex.split(entry["command"]), [], False
for word in words:
    if skip: skip = False
    elif word in ("-o", "-MF", "-MQ", "-include"): skip = True
    elif word in ("-c", "-MD", entry["file"]) or word.startswith("-Werror"): pass
    else: keep.append(word)
directory = tempfile.mkdtemp(dir=os.path.dirname(output))
source = f"{directory}/lexer-tab.cc"
subprocess.run(["flex", "-Cf", "--outfile", source, f"--header-file={directory}/lexer-tab.hh", lexer], check=True, cwd=build)
if os.environ.get("COUNT_SCANNED"):
    #VC: count how many characters the automaton reads, to compare with the number of characters in the source
    text = open(source).read()
    marker = "\t\tyy_current_state = -yy_current_state;\n"
    text = text.replace(marker, marker + "\t\tscanned_characters += yy_cp - yy_bp;\n", 1)
    text = text.replace("YY_DECL\n{", """#include <cstdio>
static struct ScannedCharacters { unsigned long count = 0; void operator+=(long n) { count += n; } ~ScannedCharacters() { fprintf(stderr, "scanned %lu\\n", count); } } scanned_characters;
YY_DECL
{""", 1)
    assert "scanned_characters +=" in text and "struct ScannedCharacters" in text
    open(source, "w").write(text)
command = keep + ["-w", "-shared", "-I/home/user/nix/src/libexpr", *extra, source, "/home/user/nix/src/libexpr/lexer-helpers.cc", "-o", output]
sys.exit(subprocess.run(command, cwd=build).returncode)
P
