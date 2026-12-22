#pragma once
#include "rust/cxx.h"

//VC: call once, first, on the main thread
void nix_init();
//VC: parse, deep-force and print a nix expression with the real evaluator; a nix::Error becomes Err on the Rust side
rust::String evaluate(rust::Str source);
