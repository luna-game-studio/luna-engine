// Native primitives for the MoonBit systems: column access through raw pointers, the host table
// and `luna_init`, which also starts the MoonBit runtime.
#include <stdint.h>
#include <stddef.h>

typedef struct {
  const float *(*get)(uint32_t lo, uint32_t hi);
  void (*send)(uint32_t lo, uint32_t hi, float amount);
  double (*add)(double a, double b);
} LunaHost;

static const LunaHost *host;

void moonbit_init(void);

void luna_init(const LunaHost *h) {
  host = h;
  moonbit_init();
}

float lm_getf(void *p, int32_t i) { return ((float *)p)[i]; }
void lm_setf(void *p, int32_t i, float v) { ((float *)p)[i] = v; }
uint32_t lm_getu(void *p, int32_t i) { return ((uint32_t *)p)[i]; }
void lm_setu(void *p, int32_t i, uint32_t v) { ((uint32_t *)p)[i] = v; }
int32_t lm_is_null(void *p) { return p == NULL; }
void *lm_get(uint32_t lo, uint32_t hi) { return (void *)host->get(lo, hi); }
void lm_send(uint32_t lo, uint32_t hi, float amount) { host->send(lo, hi, amount); }
double lm_add(double a, double b) { return host->add(a, b); }
