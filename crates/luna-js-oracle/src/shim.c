/* Runs one program on official QuickJS: what it printed and how it ended. */

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "quickjs.h"

/* How a program ended. */
enum { ENDED_NORMAL, ENDED_THREW, ENDED_SYNTAX_ERROR, ENDED_NEVER, ENDED_LIMIT };

/* The messages of the InternalErrors QuickJS throws for its limits. */
static const char *const limits[] = { "out of memory", "stack overflow", "string too long" };

/* Whether `thrown` is the InternalError of one of QuickJS's limits. */
static int is_limit(JSContext *ctx, JSValueConst thrown)
{
    const char *message;
    size_t i;
    int found = 0;
    if (!JS_IsError(ctx, thrown))
        return 0;
    JSValue name = JS_GetPropertyStr(ctx, thrown, "name");
    const char *named = JS_ToCString(ctx, name);
    JS_FreeValue(ctx, name);
    if (named && !strcmp(named, "InternalError")) {
        JSValue text = JS_GetPropertyStr(ctx, thrown, "message");
        message = JS_ToCString(ctx, text);
        JS_FreeValue(ctx, text);
        for (i = 0; message && i < sizeof limits / sizeof *limits; i++)
            found |= !strcmp(message, limits[i]);
        JS_FreeCString(ctx, message);
    }
    JS_FreeCString(ctx, named);
    /* What reading them threw is not the program's end. */
    JS_FreeValue(ctx, JS_GetException(ctx));
    return found;
}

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

static int asked(JSRuntime *rt, void *opaque)
{
    int *times = opaque;
    return ++*times > ASKED_MOST;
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
   realm. The caller frees `outcome` with luna_oracle_free. */
void luna_oracle_run(const char *source, size_t len, Outcome *outcome)
{
    int times = 0;
    JSRuntime *rt = JS_NewRuntime();
    JSContext *ctx = rt ? JS_NewContext(rt) : NULL;
    JSValue global, program, result;

    memset(outcome, 0, sizeof *outcome);
    if (!ctx || JS_AddIntrinsicIntl(ctx))
        abort();
    JS_SetMemoryLimit(rt, (size_t)1 << 30);
    JS_SetInterruptHandler(rt, asked, &times);
    JS_SetContextOpaque(ctx, outcome);
    global = JS_GetGlobalObject(ctx);
    JS_SetPropertyStr(ctx, global, "print", JS_NewCFunction(ctx, print, "print", 0));
    JS_FreeValue(ctx, global);

    program = JS_Eval(ctx, source, len, "program.js",
                      JS_EVAL_TYPE_GLOBAL | JS_EVAL_FLAG_COMPILE_ONLY);
    if (JS_IsException(program)) {
        outcome->ended = ENDED_SYNTAX_ERROR;
        JS_FreeValue(ctx, JS_GetException(ctx));
    } else {
        result = JS_EvalFunction(ctx, program);
        if (JS_IsException(result)) {
            JSValue thrown = JS_GetException(ctx);
            if (times > ASKED_MOST) {
                outcome->ended = ENDED_NEVER;
            } else if (is_limit(ctx, thrown)) {
                outcome->ended = ENDED_LIMIT;
            } else {
                outcome->ended = ENDED_THREW;
                constructor_of(ctx, thrown, &outcome->constructor);
            }
            JS_FreeValue(ctx, thrown);
        }
        JS_FreeValue(ctx, result);
    }
    JS_FreeContext(ctx);
    JS_FreeRuntime(rt);
}

void luna_oracle_free(Outcome *outcome)
{
    free(outcome->printed.bytes);
    free(outcome->constructor.bytes);
}
