#pragma once
#include "rust/cxx.h"
#include <cstdint>

struct Event;
struct Report;

//VC: call once, first, on the main thread
void nix_init(bool with_realisations);
//VC: replay a history against a real local store in a new directory on /dev/shm, one report per event;
//VC: without a second store its view repeats the raw tables
rust::Vec<Report> replay(rust::Slice<const Event> events, bool with_files, bool with_second, bool observe_between, uint8_t name_order);
