#pragma once
#include "rust/cxx.h"

//VC: call once, first, on the main thread
void nix_init();
//VC: parse, deep-force and print a nix expression; a nix::Error becomes Err("<line of the error>|<message>")
//VC: with_lines writes every attribute as name@line, using the position nix recorded for it
rust::String evaluate(rust::Str source, bool with_lines);
//VC: the same in a forked child, so a segmentation fault becomes Err("signal <number>") instead of killing the checker
rust::String evaluate_isolated(rust::Str source, bool with_lines);
