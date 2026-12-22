#pragma once
#include "rust/cxx.h"
#include <cstdint>

struct Scenario;
struct Outcome;

//VC: call once, first; the argument is a store root that holds the instantiated derivations of graph.nix
void nix_init(rust::Str derivation_root);
//VC: build a real store with the given valid paths and roots, collect once, and report what is left
Outcome collect_once(const Scenario & scenario);
