#pragma once
#include "rust/cxx.h"
#include <cstdint>

struct Event;
struct Snapshot;

//VC: call once, first, on the main thread
void nix_init();
//VC: replay a history on two real local stores that share one database in a new directory on /dev/shm
//VC: returns what an independent third connection reads from the database after each event
rust::Vec<Snapshot> replay(rust::Slice<const Event> events);
