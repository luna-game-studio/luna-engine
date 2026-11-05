/* Drives the engine through the C API only. Exit code 0 means every check passed. */
#include <stdio.h>
#include <string.h>

#include "luna.h"

#define CHECK(cond)                                                                    \
    do {                                                                               \
        if (!(cond)) {                                                                 \
            LunaBuf err = {0};                                                         \
            luna_last_error(&err);                                                     \
            fprintf(stderr, "%s:%d: check failed: %s (last error: %s)\n", __FILE__,    \
                    __LINE__, #cond, err.ptr ? (const char *)err.ptr : "");            \
            luna_buf_free(&err);                                                       \
            return 1;                                                                  \
        }                                                                              \
    } while (0)

#define STR(s) s, strlen(s)

typedef struct { float x, y; } Vec2;

static const char *POS = "{\"name\":\"smoke::Pos\",\"size\":8,\"align\":4,\"fields\":["
                         "{\"name\":\"x\",\"offset\":0,\"kind\":\"f32\"},"
                         "{\"name\":\"y\",\"offset\":4,\"kind\":\"f32\"}]}";
static const char *VEL = "{\"name\":\"smoke::Vel\",\"size\":8,\"align\":4,\"fields\":["
                         "{\"name\":\"x\",\"offset\":0,\"kind\":\"f32\"},"
                         "{\"name\":\"y\",\"offset\":4,\"kind\":\"f32\"}]}";

static uint32_t pos_id, vel_id;
static int chunk_calls;

/* Parallel system: pos += vel. Runs concurrently on disjoint chunks. */
static LunaStatus integrate(void *user, const LunaChunk *chunk, LunaCommands *cmds) {
    (void)user;
    (void)cmds;
    Vec2 *pos = (Vec2 *)chunk->columns[0];
    const Vec2 *vel = (const Vec2 *)chunk->columns[1];
    for (size_t i = 0; i < chunk->len; i++) {
        pos[i].x += vel[i].x;
        pos[i].y += vel[i].y;
    }
    __atomic_fetch_add(&chunk_calls, 1, __ATOMIC_RELAXED);
    return LUNA_OK;
}

static LunaStatus sum_x_chunk(void *user, const LunaChunk *chunk, LunaCommands *cmds) {
    (void)cmds;
    double *sum = user;
    const Vec2 *pos = (const Vec2 *)chunk->columns[0];
    for (size_t i = 0; i < chunk->len; i++) *sum += pos[i].x;
    return LUNA_OK;
}

/* Capability `smoke.sum_x`: sums Pos.x over all entities through a query on the same App. */
static LunaStatus sum_x(void *user, LunaApp *app, const char *args, size_t args_len,
                        LunaResult *result) {
    (void)user;
    (void)args;
    (void)args_len;
    LunaTerm terms[] = {{LUNA_ACCESS_READ, pos_id}};
    LunaQueryDesc desc = {terms, 1, NULL, 0, NULL, 0, NULL, 0};
    LunaQuery *q = NULL;
    LunaStatus s = luna_query_create(app, &desc, &q);
    if (s != LUNA_OK) return s;
    double sum = 0;
    s = luna_query_for_each_chunk(app, q, sum_x_chunk, &sum);
    luna_query_destroy(q);
    if (s != LUNA_OK) return s;
    char json[64];
    int n = snprintf(json, sizeof json, "{\"sum_x\":%ld}", (long)sum);
    return luna_result_set(result, json, (size_t)n);
}

/* A ball dropped on a static floor comes to rest on it; a ray from above finds it. */
static int physics(void) {
    LunaApp *app = NULL;
    CHECK(luna_app_create(&app) == LUNA_OK);
    CHECK(luna_physics_add_module(app) == LUNA_OK);
    CHECK(luna_physics_set_gravity(app, 0.0f, -9.81f, 0.0f) == LUNA_OK);
    const char *debug = "{\"enabled\": true, \"contacts\": true}";
    CHECK(luna_physics_set_debug_draw(app, debug, strlen(debug)) == LUNA_OK);
    LunaPhysicsBodyDesc floor = {
        .shape = LUNA_SHAPE_BOX, .size = {10, 0.5f, 10}, .motion_type = LUNA_MOTION_STATIC,
        .position = {0, -0.5f, 0}};
    LunaPhysicsBodyDesc ball = {
        .shape = LUNA_SHAPE_SPHERE, .size = {0.5f}, .motion_type = LUNA_MOTION_DYNAMIC,
        .position = {0, 3, 0}};
    uint64_t floor_e, ball_e;
    CHECK(luna_physics_create_body(app, &floor, &floor_e) == LUNA_OK);
    CHECK(luna_physics_create_body(app, &ball, &ball_e) == LUNA_OK);
    CHECK(luna_physics_apply_impulse(app, ball_e, 0, 100, 0) == LUNA_OK);
    for (int i = 0; i < 180; i++) CHECK(luna_app_update(app) == LUNA_OK);

    float origin[3] = {0, 10, 0}, down[3] = {0, -1, 0};
    LunaPhysicsRayHit hit;
    CHECK(luna_physics_raycast(app, origin, down, 100, &hit) == LUNA_OK);
    CHECK(hit.hit == 1 && hit.entity == ball_e);
    CHECK(hit.point[1] > 0.95f && hit.point[1] < 1.05f);

    /* A small sphere swept down from above lands on the ball, which rests asleep. */
    LunaPhysicsShapeCast cast = {
        .shape = LUNA_SHAPE_SPHERE, .size = {0.25f}, .position = {0, 10, 0},
        .direction = {0, -20, 0}};
    LunaPhysicsShapeCastHit cast_hit;
    CHECK(luna_physics_shape_cast(app, &cast, &cast_hit) == LUNA_OK);
    CHECK(cast_hit.hit == 1 && cast_hit.entity == ball_e);
    CHECK(cast_hit.normal[1] > 0.99f);
    LunaPhysicsBodyInfo info;
    CHECK(luna_physics_get_body(app, ball_e, &info) == LUNA_OK);
    CHECK(info.motion_type == LUNA_MOTION_DYNAMIC && info.active == 0 && info.mass > 500);

    LunaPhysicsStats stats;
    CHECK(luna_physics_stats(app, &stats) == LUNA_OK);
    CHECK(stats.bodies == 2 && stats.steps == 180);

    /* Save, throw the ball up, roll back: the ray finds it resting again. */
    LunaBuf state = {0};
    CHECK(luna_physics_save_state(app, &state) == LUNA_OK && state.len > 0);
    CHECK(luna_physics_apply_impulse(app, ball_e, 0, 5000, 0) == LUNA_OK);
    for (int i = 0; i < 10; i++) CHECK(luna_app_update(app) == LUNA_OK);
    CHECK(luna_physics_raycast(app, origin, down, 100, &hit) == LUNA_OK);
    CHECK(hit.point[1] > 1.5f);
    CHECK(luna_physics_restore_state(app, state.ptr, state.len) == LUNA_OK);
    CHECK(luna_buf_free(&state) == LUNA_OK);
    CHECK(luna_physics_raycast(app, origin, down, 100, &hit) == LUNA_OK);
    CHECK(hit.hit == 1 && hit.entity == ball_e);
    CHECK(hit.point[1] > 0.95f && hit.point[1] < 1.05f);
    CHECK(luna_physics_remove_body(app, ball_e) == LUNA_OK);
    CHECK(luna_physics_raycast(app, origin, down, 100, &hit) == LUNA_OK);
    CHECK(hit.hit == 1 && hit.entity == floor_e);
    CHECK(luna_app_destroy(app) == LUNA_OK);
    return 0;
}

int main(void) {
    if (physics() != 0) return 1;
    LunaApp *app = NULL;
    CHECK(luna_app_create(&app) == LUNA_OK);
    CHECK(luna_component_register(app, STR(POS), &pos_id) == LUNA_OK);
    CHECK(luna_component_register(app, STR(VEL), &vel_id) == LUNA_OK);

    enum { N = 1000 };
    uint64_t first = 0;
    for (int i = 0; i < N; i++) {
        Vec2 data[2] = {{(float)i, 0.0f}, {1.0f, 2.0f}};
        uint32_t ids[2] = {pos_id, vel_id};
        uint64_t e;
        CHECK(luna_entity_spawn(app, ids, 2, (const uint8_t *)data, sizeof data, &e) == LUNA_OK);
        if (i == 0) first = e;
    }

    CHECK(luna_module_begin(app, STR("c.smoke")) == LUNA_OK);
    LunaTerm terms[] = {{LUNA_ACCESS_WRITE, pos_id}, {LUNA_ACCESS_READ, vel_id}};
    LunaQueryDesc desc = {terms, 2, NULL, 0, NULL, 0, NULL, 0};
    uint64_t sys;
    CHECK(luna_system_add(app, STR("integrate"), LUNA_STAGE_UPDATE, &desc, integrate, NULL, true,
                          &sys) == LUNA_OK);
    const char *cap = "{\"id\":\"smoke.sum_x\",\"effects\":\"read_only\","
                      "\"summary\":\"Sums the x of every position.\"}";
    CHECK(luna_capability_register(app, STR(cap), sum_x, NULL) == LUNA_OK);
    CHECK(luna_module_end(app) == LUNA_OK);

    CHECK(luna_app_update(app) == LUNA_OK);
    CHECK(luna_app_update(app) == LUNA_OK);
    CHECK(chunk_calls >= 2);

    const uint8_t *bytes;
    size_t len;
    CHECK(luna_entity_get(app, first, pos_id, &bytes, &len) == LUNA_OK);
    Vec2 p;
    CHECK(len == sizeof p);
    memcpy(&p, bytes, sizeof p);
    CHECK(p.x == 2.0f && p.y == 4.0f);

    LunaBuf out = {0};
    CHECK(luna_capability_invoke(app, STR("smoke.sum_x"), NULL, 0, &out) == LUNA_OK);
    /* sum of 0..999 plus 2 per entity */
    CHECK(strcmp((const char *)out.ptr, "{\"sum_x\":501500}") == 0);
    luna_buf_free(&out);

    CHECK(luna_capability_invoke(app, STR("no.such"), NULL, 0, &out) == LUNA_ERR_NOT_FOUND);
    LunaBuf err = {0};
    CHECK(luna_last_error(&err) == LUNA_OK && strstr((const char *)err.ptr, "no.such"));
    luna_buf_free(&err);

    CHECK(luna_app_destroy(app) == LUNA_OK);
    puts("smoke ok");
    return 0;
}
