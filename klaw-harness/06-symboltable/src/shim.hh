#pragma once
#include "rust/cxx.h"
#include <cstdint>

struct TableReport;
struct VectorReport;

//VC: call once, first, on the main thread
void nix_init();
//VC: first symbol-table size at which the next new string forces the boost hash table to grow
uint32_t hash_growth_threshold();
//VC: boost::hash<std::string_view>, the hash SymbolTable uses
uint64_t string_hash(rust::Slice<const uint8_t> text);
//VC: build a fresh SymbolTable, fill it to prefilled_size symbols with generated names, then create() each string in order
TableReport table_replay(
    bool with_static_symbols, uint32_t prefilled_size, rust::Slice<const uint8_t> bytes, rust::Slice<const uint32_t> lengths);
//VC: the string the prefill step gives to the symbol with this dense index
rust::Vec<uint8_t> prefill_name(uint32_t index);
//VC: the statically preallocated strings in id order, read back from a table made only of them
TableReport static_symbols_report();
//VC: create() a string of UINT32_MAX bytes before position rejected_at of the replayed sequence
TableReport table_replay_with_rejected_string(
    uint32_t rejected_at, rust::Slice<const uint8_t> bytes, rust::Slice<const uint32_t> lengths);
//VC: ChunkedVector alone; shape selects <chunk size, chunk count>; value 255 means the element constructor throws
VectorReport vector_replay(uint32_t shape, rust::Slice<const uint8_t> values);
