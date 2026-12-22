#pragma once
#include "rust/cxx.h"

//VC: call once, first, on the main thread
void nix_init();
//VC: throw away the evaluator (its parsed expressions are never freed otherwise)
void reset_evaluator();
//VC: parse, force to weak head normal form twice. "<result>;<events>;<second result>;<second events>"
rust::String force_twice(rust::Str source);
//VC: parse, force deeply, print. "<printed value or error kind>;<events>"
rust::String force_deeply(rust::Str source);
//VC: force nodes of a fixed thunk graph one after another; steps holds pairs (node, outcome of the flaky primop)
rust::String force_graph(rust::Slice<const uint8_t> steps);
