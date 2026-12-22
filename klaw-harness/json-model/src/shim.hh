#pragma once
#include "rust/cxx.h"

struct Encodings;
//VC: call once, first, on the main thread
void nix_init();
//VC: evaluate an attribute set and encode it in every way that nix does
Encodings encode(rust::Slice<const uint8_t> source);
