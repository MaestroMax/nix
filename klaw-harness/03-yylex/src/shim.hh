#pragma once
#include "rust/cxx.h"
#include <cstdint>

struct LexResult;

//VC: call once, first, on the main thread
void nix_init();
//VC: run the real yylex over a source until end of input or a lexer error
LexResult lex(rust::Slice<const uint8_t> source, bool repl_bindings, bool pipe_operators);
//VC: parse, deep-force and print a nix expression with the real evaluator; a nix::Error becomes Err on the Rust side
rust::String evaluate(rust::Str source);
//VC: lex a file repeatedly and return nanoseconds per pass, for the performance notes
double lex_benchmark(rust::Slice<const uint8_t> source, uint32_t passes, bool pipe_operators);
//VC: number of tokens, for the performance notes
uint64_t lex_count(rust::Slice<const uint8_t> source, bool pipe_operators);
//VC: which source a position resolves to once more than 4 GiB of sources are registered (sizes only, no memory used)
rust::String position_table_wrap();
