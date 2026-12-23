#pragma once
#include "netgo_remote_clock.hpp"
#include <nlohmann/json.hpp>
#include <deque>
#include <array>
#include <cstring>
#include <mutex>
#include <utility>

namespace netgo::remote {
using InputEvent = nlohmann::json;
inline constexpr std::size_t input_batch_limit = 60 * 1024;
inline constexpr std::size_t input_event_limit = 128;
inline constexpr std::size_t input_text_limit = 8192;
inline constexpr std::uint64_t input_max_age_ms = 1000;
inline constexpr std::uint64_t input_apply_ms = 5000, input_ack_ms = 8000;

inline InputEvent interrupted_text(const InputEvent& event) {
 InputEvent result{{"action", "input"}, {"type", "text"}, {"done", true}, {"error", "remote_input_interrupted"}};
 if (event.contains("id")) result["id"] = event["id"];
 return result;
}

inline bool valid_input(const InputEvent& event) {
 if (!event.is_object() || !event.contains("type") || !event["type"].is_string()) return false;
 const auto integer = [&](const char* key, int low, int high) {
  auto value = event.find(key);
  return value != event.end() && value->is_number_integer() && *value >= low && *value <= high;
 };
 const auto boolean = [&](const char* key, bool optional = false) {
  auto value = event.find(key);
  return value == event.end() ? optional : value->is_boolean();
 };
 const auto type = event["type"].get<std::string>();
 if (type == "release") return event.size() == 1;
 if (type == "move") return event.size() == 3 && integer("x", 0, 65535) && integer("y", 0, 65535);
 if (type == "button") return event.size() == 3 && integer("button", 1, 3) && boolean("down");
 if (type == "key") return event.size() == 3 + event.count("extended") && integer("code", 1, 255) && boolean("down") && boolean("extended", true);
 if (type == "wheel") return event.size() == 2 + event.count("horizontal") && integer("delta", -1200, 1200) && boolean("horizontal", true);
 if (type != "text" || event.size() != 2 + event.count("id") || !event.contains("text") || !event["text"].is_string()) return false;
 if (event.contains("id") && (!event["id"].is_number_unsigned() || event["id"].get<std::uint64_t>() == 0)) return false;
 const auto& text = event["text"].get_ref<const std::string&>();
 return !text.empty() && text.size() <= input_text_limit && text.find('\0') == std::string::npos;
}

inline bool valid_input_batch(const InputEvent& batch) {
 if (!batch.is_array() || batch.empty() || batch.size() > input_event_limit) return false;
 for (const auto& event : batch) if (!valid_input(event)) return false;
 return batch.dump().size() <= input_batch_limit;
}

// Shared by every viewer. Focus loss, overload and stale backlogs discard
// pending actions and release held input before accepting fresh actions.
class InputQueue {
 struct Entry { InputEvent event; std::size_t bytes; std::uint64_t time; };
 std::mutex mutex_;
 std::deque<Entry> entries_;
 InputEvent cancelled_ = InputEvent::array();
 std::size_t bytes_ = 2;
 void reset() { entries_.clear(); bytes_ = 2; }
 void append(InputEvent event, std::uint64_t now, std::size_t bytes) {
  bytes_ += bytes; entries_.push_back({std::move(event), bytes, now});
 }
 void discard() {
  for (const auto& entry : entries_) if (entry.event["type"] == "text")
   cancelled_.push_back(interrupted_text(entry.event));
  reset();
 }
 void release(std::uint64_t now) { discard(); append({{"type", "release"}}, now, sizeof(R"({"type":"release"})")); }
 bool expired(std::uint64_t now) const {
  return !entries_.empty() && (now < entries_.front().time || now - entries_.front().time >= input_max_age_ms);
 }
public:
 bool push_batch(InputEvent events, std::uint64_t now = monotonic_time_ms()) {
  if (!events.is_array() || events.empty() || events.size() > input_event_limit) return false;
  if (events.size() == 1) return push(std::move(events[0]), now);
  // Validate and size the entire batch before locking. The queue never admits
  // a partial key pair and never serializes an event while holding the mutex.
  std::array<std::size_t, input_event_limit> sizes;
  std::size_t bytes = 0, index = 0;
  for (const auto &event : events) {
   if (!valid_input(event) || event["type"] == "release") return false;
   sizes[index] = event.dump().size() + 1;
   bytes += sizes[index++];
   if (bytes > input_batch_limit) return false;
  }
  std::lock_guard lock(mutex_);
  if (expired(now)) release(now);
  if (cancelled_.size() + entries_.size() + events.size() > input_event_limit || bytes_ + bytes > input_batch_limit) return false;
  index = 0;
  for (auto &event : events) append(std::move(event), now, sizes[index++]);
  return true;
 }
 bool push(InputEvent event, std::uint64_t now = monotonic_time_ms()) {
  if (!valid_input(event)) return false;
  auto bytes = event.dump().size() + 1;
  std::lock_guard lock(mutex_);
  if (event["type"] == "release") { release(now); return true; }
  if (expired(now)) release(now);
  if (event["type"] == "move" && !entries_.empty() && entries_.back().event["type"] == "move") {
   bytes_ -= entries_.back().bytes; entries_.pop_back();
  }
  if (cancelled_.size() + entries_.size() >= input_event_limit || bytes_ + bytes > input_batch_limit) {
   // Text submissions can be retried; never erase earlier text to accept more.
   if (event["type"] != "text") release(now);
   return false;
  }
  append(std::move(event), now, bytes); return true;
 }
private:
 InputEvent drain() {
  auto batch = InputEvent::array();
  for (auto& entry : entries_) batch.push_back(std::move(entry.event));
  reset(); return batch;
 }
public:
 // Cancellation receipts travel only between local queues and the viewer.
 // They are never valid input events on the wire.
 InputEvent take(std::uint64_t now = monotonic_time_ms()) {
  std::lock_guard lock(mutex_);
  if (expired(now)) release(now);
  if (!cancelled_.empty()) return std::exchange(cancelled_, InputEvent::array());
  return entries_.empty() ? InputEvent() : drain();
 }
 // The C ABI uses zero bytes for no events. Do not allocate, serialize or parse
 // an empty JSON array on every idle media poll.
 int read(char *output, std::size_t capacity, std::size_t *length) noexcept {
  if (!length) return -1;
  *length = 0;
  if (!output || capacity < input_batch_limit) return -1;
  try {
   auto batch = take();
   if (batch.empty()) return 0;
   auto text = batch.dump();
   if (text.size() > capacity) return -1;
   std::memcpy(output, text.data(), text.size());
   *length = text.size();
   return 0;
  } catch (...) { return -1; }
 }
 void interrupt() { std::lock_guard lock(mutex_); discard(); }
 InputEvent receipts(std::uint64_t now = monotonic_time_ms()) {
  std::lock_guard lock(mutex_);
  if (expired(now)) release(now);
  return cancelled_.empty() ? InputEvent() : std::exchange(cancelled_, InputEvent::array());
 }
 void clear() { std::lock_guard lock(mutex_); reset(); cancelled_.clear(); }
};
}
