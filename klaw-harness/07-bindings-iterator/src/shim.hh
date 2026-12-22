#pragma once
#include "rust/cxx.h"
#include <cstdint>

struct AttrPlain;
struct UpdateReport;

//VC: call once, first, on the main thread
void nix_init();
//VC: builds the layers (index 0 is the bottom) and runs an iterator script on two registers; returns every observation
rust::Vec<AttrPlain> run_iterator_script(
    rust::Slice<const AttrPlain> attrs, rust::Slice<const uint32_t> layer_lengths, rust::Slice<const uint8_t> script);
//VC: Bindings::size(), the cached count of unique names in the chain
uint32_t bindings_size(rust::Slice<const AttrPlain> attrs, rust::Slice<const uint32_t> layer_lengths);
//VC: parses and evaluates `[ set checks ]` with the real evaluator and the given layering threshold
UpdateReport evaluate_update(rust::Str source, uint32_t threshold);
