#pragma once
#include "rust/cxx.h"
#include <cstdint>

struct PartyProgram;
struct ScheduleEvent;
struct WorldView;
struct SlotEvent;
struct SlotView;
struct GuardEvent;
struct GuardView;

//VC: call once, first, on the main thread
void nix_init();
//VC: run a schedule from scratch: real PathLocks, real flock and files, one fiber per party, switched at each system call
WorldView replay_schedule(rust::Slice<const PartyProgram> programs, rust::Slice<const ScheduleEvent> schedule);
//VC: replay construction, moves, unlocking and destruction of three PathLocks variables in one party
SlotView replay_slots(rust::Slice<const SlotEvent> events);
//VC: replay FdLock guards: guards 0 and 1 share one descriptor, guard 2 is the exclusive side on its own descriptor
GuardView replay_guards(rust::Slice<const GuardEvent> events);
