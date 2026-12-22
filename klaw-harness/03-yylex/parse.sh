export NIX_REMOTE=dummy://
time /tmp/claude-0/s/371169611920/scratchpad/harness/03-yylex/repro/nix-instantiate --parse /tmp/claude-0/s/371169611920/scratchpad/harness/03-yylex/performance/plus-20000.nix | wc -c
time /tmp/claude-0/s/371169611920/scratchpad/harness/03-yylex/repro/nix-instantiate --parse /tmp/claude-0/s/371169611920/scratchpad/harness/03-yylex/performance/plus-spaced-20000.nix | wc -c
