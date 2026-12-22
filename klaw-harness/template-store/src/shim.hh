#pragma once
#include "rust/cxx.h"
#include <cstdint>

struct LockEvent;

//VC: call once, first, on the main thread
void nix_init();
//VC: replay a history against real PathLocks in a new directory on /dev/shm.
//VC: one entry per event: 1 = lock attempt succeeded, 0 = refused, 2 = unlocked
rust::Vec<uint8_t> replay_locks(rust::Slice<const LockEvent> events);
//VC: open a real local store in a new directory, add one text path, return whether it is then valid
bool store_smoke();
