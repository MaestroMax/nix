#pragma once
#include "rust/cxx.h"
#include <cstdint>

struct StoreEvent;
struct StepResult;

//VC: call once, first, on the main thread
void nix_init();
//VC: replay a history of processes using one real local store in a new directory; one result per event
rust::Vec<StepResult> replay_store(uint8_t seed, bool shared_process, rust::Slice<const StoreEvent> events);
//VC: number of checkInterrupt() calls that one full collection of the given seed makes on the collecting thread
uint32_t interruption_points(uint8_t seed);
