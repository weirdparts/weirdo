#include <stddef.h>
#include <stdint.h>
// The C heap is private to Arduino. MicroPython retains its upstream GC heap.
#if defined(__riscv)
extern "C" {
void *weird_arduino_malloc(size_t);
void *weird_arduino_calloc(size_t, size_t);
void *weird_arduino_realloc(void *, size_t);
void weird_arduino_free(void *);
void *malloc(size_t size) {
    return weird_arduino_malloc(size);
}
void *calloc(size_t count, size_t size) {
    return weird_arduino_calloc(count, size);
}
void *realloc(void *ptr, size_t size) {
    return weird_arduino_realloc(ptr, size);
}
void free(void *ptr) {
    weird_arduino_free(ptr);
}
// Newlib's numeric conversion routines use its reentrant allocation hooks.
struct _reent;
void *_malloc_r(_reent *, size_t size) {
    return malloc(size);
}
void *_calloc_r(_reent *, size_t count, size_t size) {
    return calloc(count, size);
}
void *_realloc_r(_reent *, void *ptr, size_t size) {
    return realloc(ptr, size);
}
void _free_r(_reent *, void *ptr) {
    free(ptr);
}
// Newlib's internal allocation assertions terminate rather than requiring a
// separate stdio/syscall runtime. Serial remains the configured console owner.
[[noreturn]] void __assert_func(const char *, int, const char *, const char *) {
    __builtin_trap();
}
// C++ ABI failure hooks. The shared trap reporter records the fault PC.
[[noreturn]] void __cxa_pure_virtual() { __builtin_trap(); }
[[noreturn]] void __cxa_deleted_virtual() { __builtin_trap(); }
}
// Exceptions are disabled. Ordinary new terminates on exhaustion rather than
// returning a null pointer that the C++ language lets callers assume is nonnull.
void *operator new(size_t size) {
    if (void *ptr = weird_arduino_malloc(size))
        return ptr;
    __builtin_trap();
}
void *operator new[](size_t size) {
    return ::operator new(size);
}
void operator delete(void *ptr) noexcept {
    weird_arduino_free(ptr);
}
void operator delete[](void *ptr) noexcept {
    weird_arduino_free(ptr);
}
void operator delete(void *ptr, size_t) noexcept {
    weird_arduino_free(ptr);
}
void operator delete[](void *ptr, size_t) noexcept {
    weird_arduino_free(ptr);
}
#endif
