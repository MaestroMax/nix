#pragma once
#include "rust/cxx.h"

struct Observation;
struct FinalSelect;

//VC: call once, first, on the main thread
void nix_init();
//VC: source is `_: [ form0 form1 ... ]`. Per form: a fresh call forces only that form; then one shared call forces all in order
rust::Vec<Observation> evaluate_forms(rust::Str source, uint32_t probe_count);
//VC: source must parse to an ExprSelect; calls evalExceptFinalSelect as `:doc` in the repl does, then evaluates the whole expression
FinalSelect final_select(rust::Str source);
