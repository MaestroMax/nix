#pragma once
#include "rust/cxx.h"
#include <cstddef>
#include <cstdint>

//VC: call once, first, on the main thread; interned names get symbol numbers in the given order
void nix_init(rust::Slice<const rust::Str> names_to_intern);
//VC: call the real EvalState::callFunction once per group, feeding each result into the next group
rust::String call_in_groups(rust::Str callee, rust::Slice<const rust::Str> arguments, rust::Slice<const size_t> group_sizes);
//VC: same call expressed as a chain of delayed applications (what builtins.map creates), forced at the end
rust::String call_delayed(rust::Str callee, rust::Slice<const rust::Str> arguments);
//VC: apply `prefix` once, then use that one partial application for `first`, `second` and `first` again
rust::Vec<rust::String> call_shared_prefix(rust::Str callee, rust::Slice<const rust::Str> prefix, rust::Slice<const rust::Str> first, rust::Slice<const rust::Str> second);
//VC: true when every callFunction so far gave back its call depth, including those that threw
bool call_depth_is_balanced();
