#pragma once
#include "rust/cxx.h"
#include <cstdint>

struct Description;
struct Mapping;
struct Rendered;

//VC: call once, first, on the main thread
void nix_init();
//VC: the placeholder of one of the five possible built inputs, or of the derivation's own output (index 5)
rust::String placeholder(uint8_t input);
//VC: run tryResolve with a fixed mapping from inputs to paths
Rendered resolve(const Description & description, rust::Slice<const Mapping> mapping);
//VC: run tryResolve again on an already resolved derivation, with a mapping that must not be asked
Rendered resolve_twice(const Description & description, rust::Slice<const Mapping> mapping);
//VC: build the same derivation directly from plain source paths, as if the realised paths had been written by hand
Rendered instantiate(const Description & description, rust::Slice<const rust::String> sources);
