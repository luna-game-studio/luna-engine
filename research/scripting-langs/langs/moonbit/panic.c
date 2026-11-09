// The runtime's panic without its backtrace support (which needs libbacktrace): abort.
#include <stdlib.h>

_Noreturn void moonbit_panic(void) { abort(); }
