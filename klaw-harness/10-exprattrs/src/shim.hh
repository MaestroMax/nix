#pragma once
#include "rust/cxx.h"

//VC: call once, first, on the main thread
void nix_init();
//VC: parse once, then run ExprAttrs::eval twice on the same AST (second time forcing attributes in reverse order).
//VC: returns "line;name=value@line;..." for the set, or Err with the nix message
rust::String describe_attribute_set(rust::Str source);
