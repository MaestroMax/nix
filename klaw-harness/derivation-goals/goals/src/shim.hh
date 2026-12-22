#pragma once
#include "rust/cxx.h"
#include <cstdint>

struct Node;
struct Configuration;
struct Step;
struct Outcome;

//VC: call once, first, on the main thread
void nix_init();
//VC: write the derivations of a graph to a new store, run every step with the real goals, report each outcome
rust::Vec<Outcome> replay(rust::Slice<const Node> graph, const Configuration & configuration, rust::Slice<const Step> steps);
