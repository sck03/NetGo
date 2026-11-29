#pragma once
#include <cstdio>
#include <cstdlib>

// Test operations and checks must execute in Release builds as well as Debug.
#define CHECK(condition) do { \
    if (!(condition)) { \
        std::fprintf(stderr, "%s:%d: check failed: %s\n", __FILE__, __LINE__, #condition); \
        std::abort(); \
    } \
} while (false)
