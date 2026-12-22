#pragma once
#include "rust/cxx.h"
#include <cstdint>

struct AttrPlain;

//VC: call once, first, on the main thread
void nix_init();
//VC: layers[0] is the bottom layer; every later layer is stacked on top with layerOnTopOf.
//VC: returns the merged iteration order as (name, value id), as produced by Bindings::iterator
rust::Vec<AttrPlain> bindings_iterate(rust::Slice<const AttrPlain> attrs, rust::Slice<const uint32_t> layer_lengths);
//VC: Bindings::get for each queried name; missing names come back as value 0
rust::Vec<uint32_t> bindings_get(
    rust::Slice<const AttrPlain> attrs, rust::Slice<const uint32_t> layer_lengths, rust::Slice<const uint32_t> names);
//VC: Bindings::size(), i.e. the cached count of unique names in the chain
uint32_t bindings_size(rust::Slice<const AttrPlain> attrs, rust::Slice<const uint32_t> layer_lengths);
