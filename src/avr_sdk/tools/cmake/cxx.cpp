// Parts of the C++ library that avr-gcc does not have. The linker skips the unused ones, and the program may define its own.

#include <stddef.h>
#include <stdlib.h>

#define WEAK __attribute__((weak))

WEAK void *operator new(size_t size) { return malloc(size); }
WEAK void *operator new[](size_t size) { return malloc(size); }
WEAK void operator delete(void *p) noexcept { free(p); }
WEAK void operator delete[](void *p) noexcept { free(p); }
WEAK void operator delete(void *p, size_t) noexcept { free(p); }
WEAK void operator delete[](void *p, size_t) noexcept { free(p); }

extern "C" WEAK void __cxa_pure_virtual(void) { abort(); }
extern "C" WEAK void __cxa_deleted_virtual(void) { abort(); }
