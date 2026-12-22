#pragma once
#include "rust/cxx.h"

//VC: call once, first, on the main thread
void nix_init();
//VC: parse, deep-force and print a nix expression with the real evaluator; a nix::Error becomes Err on the Rust side
rust::String evaluate(rust::Str source);
//VC: run source with a debugger callback installed, in a forked child so that a crash is an answer, not an abort.
//VC: Returns "NAME=VALUE;" for each comma separated name the FIRST debugger stop shows, or "crash SIGNAL", or "no stop"
rust::String debugger_view(rust::Str source, rust::Str names);
