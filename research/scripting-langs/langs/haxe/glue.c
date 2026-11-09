// Turns the HL/C output of Systems.hx into a shared library with the scripts' C ABI: includes
// the generated main translation unit (with its `main` renamed), provides the `lhost` natives
// over the host table, and starts the HashLink runtime in `luna_init` the way HL/C's `main` does.
#define main hlc_unused_main
#include "systems.c"
#undef main

#define EXPORT __attribute__((visibility("default")))

typedef struct {
  const float *(*get)(uint32_t lo, uint32_t hi);
  void (*send)(uint32_t lo, uint32_t hi, float amount);
  double (*add)(double a, double b);
} LunaHost;

static const LunaHost *host;

vbyte *lhost_get(int lo, int hi) { return (vbyte *)host->get((uint32_t)lo, (uint32_t)hi); }
void lhost_send(int lo, int hi, float amount) { host->send((uint32_t)lo, (uint32_t)hi, amount); }
double lhost_add(double a, double b) { return host->add(a, b); }

// The GC scans this thread's stack up to here; the systems never allocate, so it never runs
// while a chunk is on the stack.
static vdynamic *stack_root;

EXPORT void luna_init(const LunaHost *h) {
  static int started;
  host = h;
  if (started) return;
  started = 1;
  bool exc = false;
  static hl_type_fun tf = {0};
  static hl_type clt = {0};
  static vclosure cl = {0};
  sys_global_init();
  hl_global_init();
  hl_register_thread(&stack_root);
  hl_setup.resolve_symbol = hlc_resolve_symbol;
  hl_setup.capture_stack = hlc_capture_stack;
  hl_setup.static_call = hlc_static_call;
  hl_setup.get_wrapper = hlc_get_wrapper;
  hl_sys_init();
  tf.ret = &hlt_void;
  clt.kind = HFUN;
  clt.fun = &tf;
  cl.t = &clt;
  cl.fun = hl_entry_point;
  vdynamic *ret = hl_dyn_call_safe(&cl, NULL, 0, &exc);
  if (exc) hl_print_uncaught_exception(ret);
}

EXPORT void luna_set_frame(uint32_t f, uint32_t e) { Systems_setFrame((int)f, (int)e); }
EXPORT double luna_echo(double x) { return Systems_echo(x); }
EXPORT double luna_calls(uint32_t n) { return Systems_calls((int)n); }
EXPORT double luna_chunk(uint32_t sys, uint32_t n, void *c0, void *c1, void *c2) {
  return Systems_chunk((int)sys, (int)n, (vbyte *)c0, (vbyte *)c1, (vbyte *)c2);
}
