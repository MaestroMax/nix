#pragma once
#include "rust/cxx.h"
struct Step;
struct Replay;
void nix_init();
Replay replay_allocations(rust::Slice<const Step> steps);
