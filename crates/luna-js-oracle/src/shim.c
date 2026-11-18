/* Runs one program on official QuickJS: what it printed and how it ended. */

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

#include "quickjs.h"

/* How a program ended. */
enum { ENDED_NORMAL, ENDED_THREW, ENDED_SYNTAX_ERROR, ENDED_NEVER };


/* How often QuickJS may ask whether to go on, about once per 10,000 jumps and calls,
   before a program counts as one that does not end. */
#define ASKED_MOST 20000

typedef struct {
    char *bytes;
    size_t len, capacity;
} Text;

typedef struct {
    int ended;
    Text printed;
    /* The name of the constructor of what was thrown. */
    Text constructor;
    /* Whether QuickJS met one of its limits, and how many lines were printed then. */
    int limited;
    size_t limit_lines;
    /* How many of the jobs after the program threw. */
    size_t job_errors;
} Outcome;

static void push(Text *text, const char *bytes, size_t len)
{
    if (text->len + len > text->capacity) {
        text->capacity = (text->len + len) * 2;
        text->bytes = realloc(text->bytes, text->capacity);
        if (!text->bytes)
            abort();
    }
    memcpy(text->bytes + text->len, bytes, len);
    text->len += len;
}

/* Appends `value` as a string: printable ASCII as itself, and every other UTF-16 code
   unit, and the backslash, as \uXXXX. Returns -1 when the conversion threw. */
static int push_value(JSContext *ctx, Text *text, JSValueConst value)
{
    size_t len, i = 0;
    /* CESU-8: every code unit is one sequence of at most three bytes. */
    const char *bytes = JS_ToCStringLen2(ctx, &len, value, 1);
    if (!bytes)
        return -1;
    while (i < len) {
        unsigned unit = (unsigned char)bytes[i++];
        if (unit >= 0xe0 && i + 1 < len) {
            unit = (unit & 0x0f) << 12 | (bytes[i] & 0x3f) << 6 | (bytes[i + 1] & 0x3f);
            i += 2;
        } else if (unit >= 0xc0 && i < len) {
            unit = (unit & 0x1f) << 6 | (bytes[i] & 0x3f);
            i += 1;
        }
        if (unit >= 0x20 && unit < 0x7f && unit != '\\') {
            char one = (char)unit;
            push(text, &one, 1);
        } else {
            char escaped[8];
            snprintf(escaped, sizeof escaped, "\\u%04x", unit);
            push(text, escaped, 6);
        }
    }
    JS_FreeCString(ctx, bytes);
    return 0;
}

/* Called where QuickJS throws for one of its limits: records the first, with the lines
   printed before it. */
void luna_oracle_limit(JSContext *ctx)
{
    Outcome *outcome = JS_GetContextOpaque(ctx);
    size_t i;
    if (!outcome || outcome->limited)
        return;
    outcome->limited = 1;
    for (i = 0; i < outcome->printed.len; i++)
        outcome->limit_lines += outcome->printed.bytes[i] == '\n';
}

/* gc(): runs the cycle collector. */
static JSValue gc(JSContext *ctx, JSValueConst this_val, int argc, JSValueConst *argv)
{
    JS_RunGC(JS_GetRuntime(ctx));
    return JS_UNDEFINED;
}

/* __now(): a monotonic clock in milliseconds, finer than Date.now(), for timed runs. */
static JSValue now(JSContext *ctx, JSValueConst this_val, int argc, JSValueConst *argv)
{
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return JS_NewFloat64(ctx, (double)ts.tv_sec * 1e3 + (double)ts.tv_nsec / 1e6);
}

/* print(...values): a line of the values as strings, a space between them. */
static JSValue print(JSContext *ctx, JSValueConst this_val, int argc, JSValueConst *argv)
{
    Outcome *outcome = JS_GetContextOpaque(ctx);
    Text line = {0};
    int i;
    for (i = 0; i < argc; i++) {
        if (i)
            push(&line, " ", 1);
        if (push_value(ctx, &line, argv[i])) {
            free(line.bytes);
            return JS_EXCEPTION;
        }
    }
    push(&line, "\n", 1);
    push(&outcome->printed, line.bytes, line.len);
    free(line.bytes);
    return JS_UNDEFINED;
}

/* How long a program may run, in seconds, before it counts as one that does not end:
   a bound on what the count of questions misses, such as a slow built-in in a loop. */
#define SECONDS_MOST 20

typedef struct {
    int times;
    time_t started;
    /* Whether a question came after the time ran out. */
    int timed_out;
} Asked;

static int asked(JSRuntime *rt, void *opaque)
{
    Asked *asked = opaque;
    if (difftime(time(NULL), asked->started) > SECONDS_MOST)
        asked->timed_out = 1;
    return ++asked->times > ASKED_MOST || asked->timed_out;
}

/* A program's modules: each starts at a line `//# module <name>`, and what is before the
   first runs as a script before them. */
#define MODULE_MARK "\n//# module "

typedef struct {
    const char *source;
    size_t len;
} Modules;

/* The text of the module called `name`, in a buffer the caller frees; NULL when there is
   none. */
static char *section(Modules *modules, const char *name, size_t *len)
{
    const char *at = modules->source, *end = modules->source + modules->len;
    size_t mark = strlen(MODULE_MARK), named = strlen(name);
    while ((at = strstr(at, MODULE_MARK)) != NULL) {
        const char *text = at + mark, *line = strchr(text, '\n');
        if (!line)
            line = end;
        if ((size_t)(line - text) == named && !memcmp(text, name, named)) {
            const char *next = strstr(line, MODULE_MARK);
            char *copy;
            *len = (next ? next : end) - line;
            copy = malloc(*len + 1);
            memcpy(copy, line, *len);
            copy[*len] = 0;
            return copy;
        }
        at = text;
    }
    return NULL;
}

/* Compiles the module called `name`, which then counts as loaded. */
static JSValue compile_section(JSContext *ctx, Modules *modules, const char *name)
{
    size_t len;
    char *text = section(modules, name, &len);
    JSValue compiled;
    if (!text)
        return JS_ThrowReferenceError(ctx, "no module called '%s'", name);
    compiled = JS_Eval(ctx, text, len, name, JS_EVAL_TYPE_MODULE | JS_EVAL_FLAG_COMPILE_ONLY);
    free(text);
    return compiled;
}

static JSModuleDef *load_section(JSContext *ctx, const char *name, void *opaque)
{
    JSValue compiled = compile_section(ctx, opaque, name);
    JSModuleDef *module;
    if (JS_IsException(compiled))
        return NULL;
    module = JS_VALUE_GET_PTR(compiled);
    JS_FreeValue(ctx, compiled);
    return module;
}

/* The name of the constructor of `thrown`, when it is an object that has one that is a
   string. */
static void constructor_of(JSContext *ctx, JSValueConst thrown, Text *name)
{
    JSValue constructor;
    if (!JS_IsObject(thrown))
        return;
    constructor = JS_GetPropertyStr(ctx, thrown, "constructor");
    JSValue named = JS_IsException(constructor)
        ? JS_EXCEPTION
        : JS_GetPropertyStr(ctx, constructor, "name");
    if (JS_IsString(named))
        push_value(ctx, name, named);
    JS_FreeValue(ctx, named);
    JS_FreeValue(ctx, constructor);
    /* What reading the name threw is not the program's end. */
    JS_FreeValue(ctx, JS_GetException(ctx));
}

/* Runs the `len` bytes of `source`, which a zero byte follows, as a script of a new
   realm, then the jobs it queued; a timed run's realm also has `__now`. The caller frees
   `outcome` with luna_oracle_free. */
void luna_oracle_run(const char *source, size_t len, int timed, Outcome *outcome)
{
    Asked asking = {0, time(NULL), 0};
    JSRuntime *rt = JS_NewRuntime();
    JSContext *ctx = rt ? JS_NewContext(rt) : NULL;
    JSValue global, program, result, evaluated = JS_UNDEFINED;
    const char *first = strstr(source, MODULE_MARK);
    Modules modules = {source, len};

    memset(outcome, 0, sizeof *outcome);
    if (!ctx || JS_AddIntrinsicIntl(ctx))
        abort();
    JS_SetMemoryLimit(rt, (size_t)1 << 30);
    /* A timed run is a benchmark that ends: nothing stops it. */
    if (!timed)
        JS_SetInterruptHandler(rt, asked, &asking);
    JS_SetModuleLoaderFunc(rt, NULL, load_section, &modules);
    JS_SetContextOpaque(ctx, outcome);
    global = JS_GetGlobalObject(ctx);
    JS_SetPropertyStr(ctx, global, "print", JS_NewCFunction(ctx, print, "print", 0));
    JS_SetPropertyStr(ctx, global, "gc", JS_NewCFunction(ctx, gc, "gc", 0));
    if (timed)
        JS_SetPropertyStr(ctx, global, "__now", JS_NewCFunction(ctx, now, "__now", 0));
    JS_FreeValue(ctx, global);

    {
        /* QuickJS reads a zero byte after the text. */
        size_t script_len = first ? (size_t)(first - source) : len;
        char *script = malloc(script_len + 1);
        memcpy(script, source, script_len);
        script[script_len] = 0;
        program = JS_Eval(ctx, script, script_len, "program.js",
                          JS_EVAL_TYPE_GLOBAL | JS_EVAL_FLAG_COMPILE_ONLY);
        free(script);
    }
    if (JS_IsException(program)) {
        outcome->ended = ENDED_SYNTAX_ERROR;
        JS_FreeValue(ctx, JS_GetException(ctx));
    } else {
        result = JS_EvalFunction(ctx, program);
        if (first && !JS_IsException(result)) {
            /* Then the first module, which imports the others. */
            const char *name = first + strlen(MODULE_MARK), *line = strchr(name, '\n');
            char entry[256] = {0};
            JSValue compiled;
            memcpy(entry, name, line && line - name < 255 ? (size_t)(line - name) : 0);
            compiled = compile_section(ctx, &modules, entry);
            JS_FreeValue(ctx, result);
            result = JS_IsException(compiled) ? JS_EXCEPTION : JS_EvalFunction(ctx, compiled);
            if (!JS_IsException(result))
                evaluated = JS_DupValue(ctx, result);
        }
        if (JS_IsException(result)) {
            JSValue thrown = JS_GetException(ctx);
            if (asking.times > ASKED_MOST || asking.timed_out) {
                outcome->ended = ENDED_NEVER;
            } else {
                outcome->ended = ENDED_THREW;
                constructor_of(ctx, thrown, &outcome->constructor);
            }
            JS_FreeValue(ctx, thrown);
        }
        JS_FreeValue(ctx, result);
        /* Then the jobs the program queued, and those they queue, unless it did not end.
           What a job throws is not the program's end, but counted. */
        while (outcome->ended != ENDED_NEVER) {
            JSContext *job_ctx;
            int ran = JS_ExecutePendingJob(rt, &job_ctx);
            if (ran == 0)
                break;
            if (ran < 0) {
                if (asking.times > ASKED_MOST || asking.timed_out) {
                    outcome->ended = ENDED_NEVER;
                } else {
                    outcome->job_errors++;
                }
                JS_FreeValue(ctx, JS_GetException(ctx));
            }
        }
    }
    /* A module whose evaluation was rejected threw what it was rejected with. */
    if (outcome->ended == ENDED_NORMAL && JS_IsObject(evaluated)
        && JS_PromiseState(ctx, evaluated) == JS_PROMISE_REJECTED) {
        JSValue reason = JS_PromiseResult(ctx, evaluated);
        outcome->ended = ENDED_THREW;
        constructor_of(ctx, reason, &outcome->constructor);
        JS_FreeValue(ctx, reason);
    }
    JS_FreeValue(ctx, evaluated);
    JS_FreeContext(ctx);
    JS_FreeRuntime(rt);
}

void luna_oracle_free(Outcome *outcome)
{
    free(outcome->printed.bytes);
    free(outcome->constructor.bytes);
}

/* Every module a module compiled without running requests: an empty one, since a compile
   loads what a module imports but links nothing. */
static JSModuleDef *load_empty(JSContext *ctx, const char *name, void *opaque)
{
    JSValue compiled = JS_Eval(ctx, "", 0, name, JS_EVAL_TYPE_MODULE | JS_EVAL_FLAG_COMPILE_ONLY);
    JSModuleDef *module;
    (void)opaque;
    if (JS_IsException(compiled))
        return NULL;
    module = JS_VALUE_GET_PTR(compiled);
    JS_FreeValue(ctx, compiled);
    return module;
}

/* Compiles the `len` bytes of `source`, which a zero byte follows, as a script or as a
   module without running it: 0 when it compiles, 1 on a SyntaxError, 2 when QuickJS met one
   of its own limits (its stack, its memory). */
int luna_oracle_compile(const char *source, size_t len, int module)
{
    JSRuntime *rt = JS_NewRuntime();
    JSContext *ctx = rt ? JS_NewContextRaw(rt) : NULL;
    JSValue compiled;
    int ended = 0;

    if (!ctx || JS_AddIntrinsicBaseObjects(ctx) || JS_AddIntrinsicEval(ctx))
        abort();
    JS_AddIntrinsicRegExpCompiler(ctx);
    JS_SetMemoryLimit(rt, (size_t)1 << 30);
    JS_SetModuleLoaderFunc(rt, NULL, load_empty, NULL);
    compiled = JS_Eval(ctx, source, len, module ? "module.js" : "script.js",
                       (module ? JS_EVAL_TYPE_MODULE : JS_EVAL_TYPE_GLOBAL) |
                       JS_EVAL_FLAG_COMPILE_ONLY);
    if (JS_IsException(compiled)) {
        JSValue thrown = JS_GetException(ctx);
        JSValue name = JS_GetPropertyStr(ctx, thrown, "name");
        JSValue message = JS_GetPropertyStr(ctx, thrown, "message");
        const char *text = JS_ToCString(ctx, name), *why = JS_ToCString(ctx, message);
        /* The parser reports its stack's limit as a SyntaxError. */
        ended = text && strcmp(text, "SyntaxError") == 0 &&
                !(why && strstr(why, "stack overflow")) ? 1 : 2;
        JS_FreeCString(ctx, why);
        JS_FreeCString(ctx, text);
        JS_FreeValue(ctx, message);
        JS_FreeValue(ctx, name);
        JS_FreeValue(ctx, thrown);
    } else {
        JS_FreeValue(ctx, compiled);
    }
    JS_FreeContext(ctx);
    JS_FreeRuntime(rt);
    return ended;
}

/* Compiles each of the `count` sources, each of `lens` bytes that a zero byte follows, as a
   script or as a module without running it, one after another in one realm: how many
   compiled. */
size_t luna_oracle_compile_all(const char *const *sources, const size_t *lens,
                               const int *modules, size_t count)
{
    JSRuntime *rt = JS_NewRuntime();
    JSContext *ctx = rt ? JS_NewContextRaw(rt) : NULL;
    size_t compiled = 0, i;

    if (!ctx || JS_AddIntrinsicBaseObjects(ctx) || JS_AddIntrinsicEval(ctx))
        abort();
    JS_AddIntrinsicRegExpCompiler(ctx);
    JS_SetMemoryLimit(rt, (size_t)1 << 30);
    JS_SetModuleLoaderFunc(rt, NULL, load_empty, NULL);
    for (i = 0; i < count; i++) {
        JSValue value = JS_Eval(ctx, sources[i], lens[i], modules[i] ? "module.js" : "script.js",
                                (modules[i] ? JS_EVAL_TYPE_MODULE : JS_EVAL_TYPE_GLOBAL) |
                                JS_EVAL_FLAG_COMPILE_ONLY);
        if (JS_IsException(value))
            JS_FreeValue(ctx, JS_GetException(ctx));
        else
            compiled++;
        JS_FreeValue(ctx, value);
    }
    JS_FreeContext(ctx);
    JS_FreeRuntime(rt);
    return compiled;
}
