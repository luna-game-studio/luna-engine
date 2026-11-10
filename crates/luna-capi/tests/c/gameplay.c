/* `game.combat` from C: the damage zones of the example module `luna-example-gameplay`, with the
 * same data contract and systems, registered through the C API. The program runs an engine with
 * the module and serves agents over the agent link until it is killed:
 *
 *     gameplay <port of the MCP bridge>
 *
 * Both systems run once per fixed step on the one row of the `luna-ecs::FixedTime` query (the
 * `luna.core` singleton), read the step's records from their channels, look entities up with
 * `luna_commands_get` and write through commands. */
#define _POSIX_C_SOURCE 199309L

#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

#include "luna.h"

#define STR(s) s, sizeof(s) - 1
#define CONTRACT "\"luna-example-gameplay::"

typedef struct { float current, max; } Health;
typedef struct { float damage; } DamageZone;
typedef struct { uint32_t count, missed; uint64_t entities[8]; } Inside;
typedef struct { uint64_t target, source; float amount, health; } HitEvent;
typedef struct { uint64_t step, sensor, other; uint32_t sub_shape_other, kind; } TriggerEvent;
typedef struct { uint64_t entity; uint32_t count, fired; } TimerFired;
typedef struct { uint32_t count, ids[15]; } Tags;
/* The leading fields of `luna-ecs::FixedTime`; only row 0 of its column is read. */
typedef struct { double dt; uint64_t step; } FixedTime;

/* Ids looked up at load, and channel cursors that only skip records already read. */
typedef struct {
    uint32_t health, zone, inside, tags, hits, triggers, fired, damageable;
    uint64_t trigger_cursor, fired_cursor;
} Combat;

/* Entities and the values of one component this step's commands will write. */
typedef struct {
    size_t len, cap, size;
    uint64_t *entities;
    uint8_t *values;
} Pending;

static void *pending_find(Pending *p, uint64_t e) {
    for (size_t i = 0; i < p->len; i++)
        if (p->entities[i] == e) return p->values + i * p->size;
    return NULL;
}

static void *pending_add(Pending *p, uint64_t e) {
    if (p->len == p->cap) {
        p->cap = p->cap ? 2 * p->cap : 8;
        p->entities = realloc(p->entities, p->cap * sizeof *p->entities);
        p->values = realloc(p->values, p->cap * p->size);
        if (!p->entities || !p->values) abort();
    }
    p->entities[p->len] = e;
    return p->values + p->len++ * p->size;
}

/* Inserts every pending value of `component` and frees the list. */
static LunaStatus pending_write(Pending *p, LunaCommands *cmds, uint32_t component) {
    LunaStatus s = LUNA_OK;
    for (size_t i = 0; i < p->len && s == LUNA_OK; i++)
        s = luna_commands_insert(cmds, p->entities[i], component, p->values + i * p->size, p->size);
    free(p->entities);
    free(p->values);
    return s;
}

/* The pending value of `component` on `e`, read from the Registry the first time: NULL if `e` lacks
 * it. Sets `*status` on failure. */
static void *pending_get(Pending *p, LunaCommands *cmds, uint64_t e, uint32_t component,
                         LunaStatus *status) {
    void *v = pending_find(p, e);
    if (v) return v;
    const uint8_t *ptr;
    size_t len;
    LunaStatus s = luna_commands_get(cmds, e, component, &ptr, &len);
    if (s == LUNA_ERR_NOT_FOUND) return NULL;
    if (s != LUNA_OK) {
        *status = s;
        return NULL;
    }
    v = pending_add(p, e);
    memcpy(v, ptr, p->size);
    return v;
}

/* Calls `each(combat, cmds, record, state)` for the records of `channel` sent in fixed step
 * `step`, from `*cursor` on. */
static LunaStatus each_record(LunaCommands *cmds, uint32_t channel, uint64_t *cursor,
                              uint64_t step, Combat *c, void *state,
                              LunaStatus (*each)(Combat *, LunaCommands *, const void *, void *)) {
    LunaBuf buf;
    size_t count;
    LunaStatus s = luna_commands_read_events(cmds, channel, cursor, &buf, &count);
    if (s != LUNA_OK) return s;
    const uint8_t *p = buf.ptr;
    for (size_t i = 0; i < count && s == LUNA_OK; i++) {
        LunaEventHeader2 h;
        memcpy(&h, p, sizeof h);
        if (h.step == step) s = each(c, cmds, p + sizeof h, state);
        p += (sizeof h + h.record_len + h.payload_len + 7) & ~(size_t)7;
    }
    luna_buf_free(&buf);
    return s;
}

static int damageable(Combat *c, LunaCommands *cmds, uint64_t e, LunaStatus *status) {
    const uint8_t *ptr;
    size_t len;
    LunaStatus s = luna_commands_get(cmds, e, c->tags, &ptr, &len);
    if (s != LUNA_OK) {
        if (s != LUNA_ERR_NOT_FOUND) *status = s;
        return 0;
    }
    Tags t;
    memcpy(&t, ptr, sizeof t);
    for (uint32_t i = 0; i < t.count && i < 15; i++)
        if (t.ids[i] == c->damageable) return 1;
    return 0;
}

static LunaStatus track_one(Combat *c, LunaCommands *cmds, const void *record, void *state) {
    TriggerEvent ev;
    memcpy(&ev, record, sizeof ev);
    LunaStatus s = LUNA_OK;
    if (!damageable(c, cmds, ev.other, &s)) return s;
    const uint8_t *zp;
    size_t len;
    s = luna_commands_get(cmds, ev.sensor, c->zone, &zp, &len);
    if (s != LUNA_OK) return s == LUNA_ERR_NOT_FOUND ? LUNA_OK : s;
    Inside *set = pending_get(state, cmds, ev.sensor, c->inside, &s);
    if (s != LUNA_OK) return s;
    /* A zone without an `Inside` gets one. */
    if (!set) set = memset(pending_add(state, ev.sensor), 0, sizeof(Inside));
    uint32_t i = 0;
    while (i < set->count && set->entities[i] != ev.other) i++;
    if (ev.kind == 0 && i == set->count) {
        if (set->count < 8)
            set->entities[set->count++] = ev.other;
        else
            set->missed++;
    } else if (ev.kind != 0 && i < set->count) {
        memmove(&set->entities[i], &set->entities[i + 1], (set->count - i - 1) * sizeof(uint64_t));
        set->entities[--set->count] = 0;
    }
    return LUNA_OK;
}

/* Follows the step's trigger records into each zone's `Inside`. */
static LunaStatus track(void *user, const LunaChunk *chunk, LunaCommands *cmds) {
    Combat *c = user;
    FixedTime t;
    memcpy(&t, chunk->columns[0], sizeof t);
    Pending inside = {.size = sizeof(Inside)};
    LunaStatus s = each_record(cmds, c->triggers, &c->trigger_cursor, t.step, c, &inside, track_one);
    LunaStatus w = pending_write(&inside, cmds, c->inside);
    return s != LUNA_OK ? s : w;
}

static LunaStatus damage_one(Combat *c, LunaCommands *cmds, const void *record, void *state) {
    TimerFired ev;
    memcpy(&ev, record, sizeof ev);
    const uint8_t *zp, *ip;
    size_t len;
    LunaStatus s = luna_commands_get(cmds, ev.entity, c->zone, &zp, &len);
    if (s == LUNA_OK) s = luna_commands_get(cmds, ev.entity, c->inside, &ip, &len);
    if (s == LUNA_ERR_NOT_FOUND) return LUNA_OK;
    if (s != LUNA_OK) return s;
    DamageZone zone;
    Inside set;
    memcpy(&zone, zp, sizeof zone);
    memcpy(&set, ip, sizeof set);
    float amount = zone.damage * (float)ev.count;
    for (uint32_t i = 0; i < set.count && s == LUNA_OK; i++) {
        Health *h = pending_get(state, cmds, set.entities[i], c->health, &s);
        if (!h) continue;
        h->current = h->current > amount ? h->current - amount : 0.0f;
        HitEvent hit = {set.entities[i], ev.entity, amount, h->current};
        s = luna_commands_send_event(cmds, c->hits, (const uint8_t *)&hit, sizeof hit, NULL, 0);
    }
    return s;
}

/* Damages what each zone whose timer fired this step holds, one `HitEvent` per hit. */
static LunaStatus apply_damage(void *user, const LunaChunk *chunk, LunaCommands *cmds) {
    Combat *c = user;
    FixedTime t;
    memcpy(&t, chunk->columns[0], sizeof t);
    Pending health = {.size = sizeof(Health)};
    LunaStatus s = each_record(cmds, c->fired, &c->fired_cursor, t.step, c, &health, damage_one);
    LunaStatus w = pending_write(&health, cmds, c->health);
    return s != LUNA_OK ? s : w;
}

static const char MANIFEST[] =
    "{\"name\": \"game.combat\", \"version\": \"0.1.0\", \"requires\": ["
    "{\"name\": \"luna.physics\", \"version\": \"^0.1\"},"
    "{\"name\": \"luna.logic\", \"version\": \"^0.1\"}],"
    "\"contract\": {\"components\": [" CONTRACT "Health\", " CONTRACT "DamageZone\", "
    CONTRACT "Inside\"], \"channels\": [" CONTRACT "HitEvent\"]}}";
static const char HEALTH[] =
    "{\"name\": " CONTRACT "Health\", \"size\": 8, \"align\": 4, \"flags\": [\"rollback\"],"
    "\"fields\": [{\"name\": \"current\", \"offset\": 0, \"kind\": \"f32\"},"
    "{\"name\": \"max\", \"offset\": 4, \"kind\": \"f32\"}]}";
static const char ZONE[] =
    "{\"name\": " CONTRACT "DamageZone\", \"size\": 4, \"align\": 4,"
    "\"fields\": [{\"name\": \"damage\", \"offset\": 0, \"kind\": \"f32\"}]}";
static const char INSIDE[] =
    "{\"name\": " CONTRACT "Inside\", \"size\": 72, \"align\": 8,"
    "\"flags\": [\"output\", \"rollback\"],"
    "\"fields\": [{\"name\": \"count\", \"offset\": 0, \"kind\": \"u32\"},"
    "{\"name\": \"missed\", \"offset\": 4, \"kind\": \"u32\"},"
    "{\"name\": \"entities\", \"offset\": 8, \"kind\": \"entity\", \"count\": 8}]}";
static const char HITS[] =
    "{\"capacity\": 4096, \"payload_bytes\": 0, \"record\": {\"name\": " CONTRACT "HitEvent\", "
    "\"size\": 24, \"align\": 8, \"fields\": ["
    "{\"name\": \"target\", \"offset\": 0, \"kind\": \"entity\"},"
    "{\"name\": \"source\", \"offset\": 8, \"kind\": \"entity\"},"
    "{\"name\": \"amount\", \"offset\": 16, \"kind\": \"f32\"},"
    "{\"name\": \"health\", \"offset\": 20, \"kind\": \"f32\"}]}}";
static const char TRACK[] =
    "{\"name\": \"game.combat.track\", \"stage\": \"fixed\", \"after\": [\"luna.physics.events\"],"
    "\"terms\": [{\"access\": \"read\", \"component\": \"luna-ecs::FixedTime\"}],"
    "\"reads\": [\"luna-logic::Tags\", " CONTRACT "DamageZone\", " CONTRACT "Inside\"],"
    "\"writes\": [" CONTRACT "Inside\"],"
    "\"reads_events\": [\"luna-physics-module::TriggerEvent\"]}";
static const char APPLY_DAMAGE[] =
    "{\"name\": \"game.combat.apply_damage\", \"stage\": \"fixed\","
    "\"terms\": [{\"access\": \"read\", \"component\": \"luna-ecs::FixedTime\"}],"
    "\"reads\": [" CONTRACT "DamageZone\", " CONTRACT "Inside\"], \"writes\": [" CONTRACT "Health\"],"
    "\"reads_events\": [\"luna-logic::TimerFired\"], \"sends\": [" CONTRACT "HitEvent\"]}";

static LunaStatus combat_load(LunaApp *app, Combat *c) {
    uint64_t id;
    LunaStatus s = luna_module_begin_manifest(app, STR(MANIFEST));
    if (s == LUNA_OK) s = luna_component_register(app, STR(HEALTH), &c->health);
    if (s == LUNA_OK) s = luna_component_register(app, STR(ZONE), &c->zone);
    if (s == LUNA_OK) s = luna_component_register(app, STR(INSIDE), &c->inside);
    if (s == LUNA_OK) s = luna_events_register(app, STR(HITS), &c->hits);
    if (s == LUNA_OK) s = luna_component_id(app, STR("luna-logic::Tags"), &c->tags);
    if (s == LUNA_OK) s = luna_events_channel(app, STR("luna-physics-module::TriggerEvent"), &c->triggers);
    if (s == LUNA_OK) s = luna_events_channel(app, STR("luna-logic::TimerFired"), &c->fired);
    if (s == LUNA_OK) s = luna_symbol_intern(app, STR("combat.damageable"), &c->damageable);
    if (s == LUNA_OK) s = luna_system_register(app, STR(TRACK), track, c, &id);
    if (s == LUNA_OK) s = luna_system_register(app, STR(APPLY_DAMAGE), apply_damage, c, &id);
    if (s == LUNA_OK) s = luna_module_end(app);
    return s;
}

static void check(LunaStatus s, const char *what) {
    if (s == LUNA_OK) return;
    LunaBuf msg;
    luna_last_error(&msg);
    fprintf(stderr, "%s failed (%d): %s\n", what, s, (const char *)msg.ptr);
    luna_buf_free(&msg);
    exit(1);
}

int main(int argc, char **argv) {
    if (argc != 2) {
        fprintf(stderr, "usage: %s <port of the MCP bridge>\n", argv[0]);
        return 2;
    }
    LunaApp *app;
    check(luna_app_create(&app), "luna_app_create");
    check(luna_app_add_module(app, STR("luna.scene")), "adding luna.scene");
    check(luna_app_add_module(app, STR("luna.logic")), "adding luna.logic");
    check(luna_app_add_module(app, STR("luna.physics")), "adding luna.physics");
    /* The agent reads and writes the Registry through script.eval. */
    check(luna_app_add_module(app, STR("luna.script")), "adding luna.script");
    uint64_t host;
    uint32_t settings;
    check(luna_singleton_get(app, STR("luna.script"), &host), "finding the script host");
    check(luna_component_id(app, STR("luna-script::ScriptSettings"), &settings), "ScriptSettings");
    check(luna_entity_set_json(app, host, settings, STR("{\"eval\": 1}")), "turning eval on");
    Combat combat = {0};
    check(combat_load(app, &combat), "loading game.combat");
    check(luna_agent_link_add_module(app, (uint16_t)atoi(argv[1])), "adding the agent link");
    const struct timespec frame = {0, 1000000};
    for (;;) {
        check(luna_app_update(app), "luna_app_update");
        nanosleep(&frame, NULL);
    }
}
