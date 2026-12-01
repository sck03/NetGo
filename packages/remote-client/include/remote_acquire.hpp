#pragma once
#include "remote_control.hpp"
#include <stdexcept>

namespace netgo::remote {
// Retry only one logical acquisition. The caller retains the request and
// idempotency key; its control adapter signs each HTTP attempt with a new nonce.
// Three attempts bound both server load and the time before user-visible failure.
template<class Operation, class Active, class Pause>
auto acquire_with_retry(Operation operation, Active active, Pause pause) -> decltype(operation()) {
    for (unsigned attempt = 0; ; ++attempt) {
        if (!active()) throw std::runtime_error("control_cancelled");
        try {
            return operation();
        } catch (const std::exception& error) {
            if (attempt == 2 || !transient_control(error)) throw;
        }
        if (!pause(250u << attempt)) throw std::runtime_error("control_cancelled");
    }
}
}
