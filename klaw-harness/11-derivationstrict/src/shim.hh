#pragma once
#include "rust/cxx.h"
#include <cstdint>

struct Instantiation;

//VC: call once, first, on the main thread; scratch is an empty directory for caches
void nix_init(rust::Str scratch, rust::Str store);
//VC: evaluate `derivationStrict <set>` and read the resulting derivation back from the store
//VC: features is a bitmask: 1 ca-derivations, 2 impure-derivations, 4 dynamic-derivations, 8 git-hashing
Instantiation instantiate(rust::Str source, uint8_t features, bool read_only);
//VC: evaluate an expression that must give a boolean; errors count as an error text
rust::String check_boolean(rust::Str source, uint8_t features);
//VC: evaluate in a forked child and return the signal that killed it, or 0
int32_t signal_in_child(rust::Str source, uint8_t features);
