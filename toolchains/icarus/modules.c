#include <dlfcn.h>
#include <string.h>

struct module {
    const char *file, *symbol;
    void *address;
};
#define VPI(name)                                                              \
    extern void (*name##_startup[])(void);
VPI(system)
VPI(v2005_math)
VPI(v2009)
VPI(va_math)
#ifndef IVL
extern void (*cocotb_startup[])(void);
void weirdo_start(void);
#endif
#ifdef IVL
int target_design(void *design);
const char *target_query(const char *key);
#endif

static const struct module modules[] = {
#ifdef IVL
    {"vvp.tgt", "target_design", (void *)target_design},
    {"vvp.tgt", "target_query", (void *)target_query},
#else
    {"cocotb.vpi", "vlog_startup_routines", cocotb_startup},
    {"cocotb.vpi", "weirdo_start", (void *)weirdo_start},
#endif
    {"system.vpi", "vlog_startup_routines", system_startup},
    {"v2005_math.vpi", "vlog_startup_routines", v2005_math_startup},
    {"v2009.vpi", "vlog_startup_routines", v2009_startup},
    {"va_math.vpi", "vlog_startup_routines", va_math_startup},
};
#define COUNT (sizeof modules / sizeof *modules)

void *dlopen(const char *path, int mode) {
    (void)mode;
    const char *slash = strrchr(path, '/');
    const char *file = slash ? slash + 1 : path;
    for (unsigned i = 0; i < COUNT; i++)
        if (!strcmp(modules[i].file, file))
            return (void *)modules[i].file;
    return 0;
}
void *dlsym(void *module, const char *name) {
    for (unsigned i = 0; i < COUNT; i++)
        if (!strcmp(modules[i].file, module) && !strcmp(modules[i].symbol, name))
            return modules[i].address;
    return 0;
}
int dlclose(void *module) {
    (void)module;
    return 0;
}
char *dlerror(void) { return "this module is not built in"; }
