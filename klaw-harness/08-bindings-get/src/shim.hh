#pragma once
#include "rust/cxx.h"
#include <cstdint>

struct LayerPlain;
struct BuilderPlain;
struct EventPlain;
struct Reading;

//VC: call once, first, on the main thread
void nix_init();
//VC: rebuild the finished chain and the open builder, apply ONE event through the real nix code path, read everything back
Reading bindings_apply(rust::Slice<const LayerPlain> chain, const BuilderPlain & builder, const EventPlain & event);
//VC: the same call in a forked child, for events that nix must refuse; returns 0 if it completed, else the fatal signal
int32_t bindings_apply_in_child(
    rust::Slice<const LayerPlain> chain, const BuilderPlain & builder, const EventPlain & event);
