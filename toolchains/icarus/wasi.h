// Included ahead of every Icarus file. WebAssembly has no processes, and this
// C++ library has no file streams, which Icarus only uses for debug dumps.
#include <stdio.h>
static inline FILE *popen(const char *command, const char *mode) {
    (void)command, (void)mode;
    return NULL;
}
static inline int pclose(FILE *file) {
    (void)file;
    return -1;
}
#ifdef __cplusplus
#include <ostream>
#include <ios>
namespace std {
struct no_ofstream : ostream {
    no_ofstream(const char * = nullptr) : ostream(nullptr) {}
    void open(const char *, ios_base::openmode) {}
};
}
#define ofstream no_ofstream
#endif
