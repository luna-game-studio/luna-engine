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

static LunaStatus fail(void *user, const LunaChunk *chunk, LunaCommands *cmds) {
    (void)user;
    (void)chunk;
    (void)cmds;
    return LUNA_ERR_FAILED;
}

/* A record of the `luna-physics-module::ContactEvent` channel; kind 0 began, 1 ended. */
typedef struct {
    uint64_t step, entity1, entity2;
    uint32_t sub_shape1, sub_shape2, kind;
    float point[3], normal[3], relative_speed;
} ContactEvent;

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
    /* The ball reports its contacts: `RigidBody.events` bit 1. */
    uint32_t rigid_body;
    CHECK(luna_component_id(app, STR("luna-physics-module::RigidBody"), &rigid_body) == LUNA_OK);
    CHECK(luna_entity_set_json(app, ball_e, rigid_body, STR("{\"events\": 1}")) == LUNA_OK);
    for (int i = 0; i < 180; i++) CHECK(luna_app_update(app) == LUNA_OK);

    /* The ball landing on the floor is the first record of the ContactEvent channel. */
    uint32_t contacts;
    CHECK(luna_events_channel(app, STR("luna-physics-module::ContactEvent"), &contacts) ==
          LUNA_OK);
    uint64_t cursor = 0;
    LunaBuf events = {0};
    size_t count = 0;
    CHECK(luna_events_read2(app, contacts, &cursor, &events, &count) == LUNA_OK && count >= 1);
    LunaEventHeader2 header;
    ContactEvent contact;
    memcpy(&header, events.ptr, sizeof header);
    CHECK(header.record_len == sizeof contact);
    memcpy(&contact, events.ptr + sizeof header, sizeof contact);
    CHECK(contact.kind == 0 && contact.entity1 == floor_e && contact.entity2 == ball_e);
    CHECK(contact.normal[1] > 0.9f && contact.step > 0 && header.step > 0);
    CHECK((header.flags & LUNA_EVENT_RESIMULATING) == 0);
    CHECK(luna_buf_free(&events) == LUNA_OK);

    float origin[3] = {0, 10, 0}, down[3] = {0, -1, 0};
    LunaPhysicsRayHit hit;
    CHECK(luna_physics_raycast(app, origin, down, 100, &hit) == LUNA_OK);
    CHECK(hit.hit == 1 && hit.entity == ball_e);
    CHECK(hit.point[1] > 0.95f && hit.point[1] < 1.05f);

    /* The same ray through the query table, limited to layer 0 (the floor's): it passes the
       ball on layer 1. */
    struct {
        float origin[3], max_distance, direction[3];
        uint32_t layers, flags;
    } ray = {{0, 10, 0}, 100, {0, -1, 0}, 1u << 0, 0};
    struct {
        uint64_t entity;
        float fraction, distance, point[3], normal[3], penetration_depth;
        uint32_t sub_shape;
    } query_hit;
    CHECK(luna_api_call(app, STR("luna.physics.query.v1"), 0, (const uint8_t *)&ray, sizeof ray,
                        (uint8_t *)&query_hit, sizeof query_hit) == LUNA_OK);
    CHECK(query_hit.entity == floor_e && query_hit.distance > 9.95f && query_hit.distance < 10.05f);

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

    /* The engine's docs describe its C functions. */
    LunaBuf doc = {0};
    const char *doc_id = "luna_physics_raycast";
    CHECK(luna_docs_get(app, doc_id, strlen(doc_id), &doc) == LUNA_OK);
    int is_c_function = 0;
    for (size_t i = 0; i + 12 <= doc.len; i++)
        is_c_function |= memcmp(doc.ptr + i, "\"c_function\"", 12) == 0;
    CHECK(is_c_function);
    CHECK(luna_buf_free(&doc) == LUNA_OK);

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

    /* A shape entity made with luna_blob_set (the floor's shape bytes) given to a new ball:
       `RigidBody.shape` is the component's first field. */
    LunaPhysicsBodyDesc far = ball;
    far.position[0] = 50;
    uint64_t far_e, shape_e, floor_shape;
    CHECK(luna_physics_create_body(app, &far, &far_e) == LUNA_OK);
    uint32_t shape_blob;
    CHECK(luna_blob_register(app, STR("luna-physics-module::shape"), &shape_blob) == LUNA_OK);
    const uint8_t *bytes;
    size_t len;
    CHECK(luna_entity_get(app, floor_e, rigid_body, &bytes, &len) == LUNA_OK);
    memcpy(&floor_shape, bytes, sizeof floor_shape);
    CHECK(luna_blob_get(app, floor_shape, shape_blob, &bytes, &len) == LUNA_OK);
    CHECK(luna_entity_spawn(app, NULL, 0, NULL, 0, &shape_e) == LUNA_OK);
    CHECK(luna_blob_set(app, shape_e, shape_blob, bytes, len) == LUNA_OK);
    uint8_t far_rb[256];
    CHECK(luna_entity_get(app, far_e, rigid_body, &bytes, &len) == LUNA_OK);
    CHECK(len <= sizeof far_rb);
    memcpy(far_rb, bytes, len);
    memcpy(far_rb, &shape_e, sizeof shape_e);
    CHECK(luna_entity_insert(app, far_e, rigid_body, far_rb, len) == LUNA_OK);
    CHECK(luna_app_update(app) == LUNA_OK);
    CHECK(luna_physics_get_body(app, far_e, &info) == LUNA_OK);
    CHECK(info.bounds_max[0] - info.bounds_min[0] > 19.9f);

    /* Platform services: clipboard round trip, an IME caret, a simulated Enter tap. */
    CHECK(luna_platform_add_module(app) == LUNA_OK);
    const char *copied = "copied";
    CHECK(luna_platform_clipboard_set(app, 0, copied, strlen(copied)) == LUNA_OK);
    LunaBuf clip = {0};
    CHECK(luna_platform_clipboard_get(app, 0, &clip) == LUNA_OK);
    CHECK(strcmp((const char *)clip.ptr, "copied") == 0);
    CHECK(luna_buf_free(&clip) == LUNA_OK);
    CHECK(luna_platform_cursor_set_shape(app, LUNA_CURSOR_IBEAM) == LUNA_OK);
    LunaRect caret = {10, 20, 2, 16};
    CHECK(luna_platform_ime_enable(app, LUNA_TEXT_PURPOSE_TEXT, &caret) == LUNA_OK);
    const char *around = "I tihnk";
    CHECK(luna_platform_ime_set_surrounding(app, around, strlen(around), 7, 7) == LUNA_OK);
    const uint8_t pixel[4] = {255, 0, 0, 255};
    CHECK(luna_platform_cursor_set_shape_image(app, LUNA_CURSOR_IBEAM, pixel, 1, 1, 0, 0) == LUNA_OK);
    CHECK(luna_platform_clipboard_set_image(app, pixel, 1, 1) == LUNA_OK);
    LunaBuf picture = {0};
    uint32_t pw = 0, ph = 0;
    CHECK(luna_platform_clipboard_get_image(app, &picture, &pw, &ph) == LUNA_OK);
    CHECK(pw == 1 && ph == 1 && picture.len == 4 && picture.ptr[0] == 255);
    CHECK(luna_buf_free(&picture) == LUNA_OK);
    const char *link = "https://example.com";
    CHECK(luna_platform_open_uri(app, link, strlen(link)) == LUNA_OK);
    const char *tap = "{\"events\":[{\"type\":\"key\",\"key\":\"Enter\"}]}";
    CHECK(luna_platform_input_simulate(app, tap, strlen(tap)) == LUNA_OK);
    CHECK(luna_platform_step(app, 1.0f / 60.0f) == LUNA_OK);
    LunaActionState accept;
    CHECK(luna_platform_action_state(app, "ui_accept", 9, &accept) == LUNA_OK);
    CHECK(accept.just_pressed == 1 && accept.pressed == 0);
    CHECK(luna_app_destroy(app) == LUNA_OK);
    return 0;
}

/* The frames the hair on `head` was simulated, from `luna_physics_hair_get`; -1 on error. */
static int hair_frames(LunaApp *app, uint64_t head) {
    LunaBuf json = {0};
    if (luna_physics_hair_get(app, head, &json) != LUNA_OK) return -1;
    const char *at = strstr((const char *)json.ptr, "\"frames\":");
    int frames = -1;
    if (at) sscanf(at + 9, "%d", &frames);
    luna_buf_free(&json);
    return frames;
}

/* A hinge, a walking character, a car, a cloth, a ragdoll and hair, all driven from C. */
static int physics_objects(void) {
    LunaApp *app = NULL;
    CHECK(luna_app_create(&app) == LUNA_OK);
    CHECK(luna_physics_add_module(app) == LUNA_OK);
    LunaPhysicsBodyDesc floor = {
        .shape = LUNA_SHAPE_BOX, .size = {20, 0.5f, 20}, .motion_type = LUNA_MOTION_STATIC,
        .position = {0, -0.5f, 0}};
    LunaPhysicsBodyDesc ball = {
        .shape = LUNA_SHAPE_SPHERE, .size = {0.25f}, .motion_type = LUNA_MOTION_DYNAMIC,
        .position = {6, 3, 0}, .allowed_dofs = 0x3f};
    uint64_t floor_e, ball_e, hinge, character, car, cloth, doll, head;
    CHECK(luna_physics_create_body(app, &floor, &floor_e) == LUNA_OK);
    CHECK(luna_physics_create_body(app, &ball, &ball_e) == LUNA_OK);
    const char *hinge_settings =
        "{\"point1\": [5, 3, 0], \"hinge_axis1\": [0, 0, 1], \"normal_axis1\": [1, 0, 0]}";
    CHECK(luna_physics_constraint_create(app, STR("hinge"), 0, ball_e, STR(hinge_settings),
                                         &hinge) == LUNA_OK);
    CHECK(luna_physics_character_create(app, STR("{\"position\": [-4, 0.9, 0]}"), &character) ==
          LUNA_OK);
    float walk[3] = {2, 0, 0};
    CHECK(luna_physics_character_move(app, character, walk, 0) == LUNA_OK);
    CHECK(luna_physics_vehicle_create(app, STR("{\"kind\": \"car\", \"position\": [0, 1, 6]}"),
                                      &car) == LUNA_OK);
    CHECK(luna_physics_vehicle_drive(app, car, 1, 0, 0, 0) == LUNA_OK);
    CHECK(luna_physics_soft_create(
              app, STR("{\"preset\": \"cloth\", \"size_x\": 6, \"position\": [0, 2, -4]}"),
              &cloth) == LUNA_OK);
    CHECK(luna_physics_ragdoll_create(app, STR("{\"position\": [-6, 0, -6]}"), &doll) == LUNA_OK);
    CHECK(luna_physics_ragdoll_set_pose(app, doll, STR("{\"mode\": \"kinematic\"}")) == LUNA_OK);
    CHECK(luna_physics_hair_add_module(app) == LUNA_OK);
    CHECK(luna_physics_hair_create(app, STR("{\"strands\": 16, \"position\": [0, 1.5, 2]}"),
                                   &head) == LUNA_OK);
    for (int i = 0; i < 90; i++) CHECK(luna_app_update(app) == LUNA_OK);

    LunaPhysicsBodyInfo info;
    CHECK(luna_physics_get_body(app, ball_e, &info) == LUNA_OK);
    CHECK(info.position[1] < 2.5f);
    LunaPhysicsCharacterState cs;
    CHECK(luna_physics_character_state(app, character, &cs) == LUNA_OK);
    CHECK(cs.ground_state == 0 && cs.ground_entity == floor_e && cs.position[0] > -2.5f);
    LunaPhysicsVehicleState vs;
    CHECK(luna_physics_vehicle_state(app, car, &vs) == LUNA_OK);
    CHECK(vs.speed > 1 && vs.wheels_in_contact == 4);
    float xyz[3 * 36];
    size_t count = 0;
    CHECK(luna_physics_soft_vertices(app, cloth, xyz, 36, &count) == LUNA_OK && count == 36);
    CHECK(xyz[1] > 1.99f && xyz[1] < 2.01f);
    LunaBuf json = {0};
    CHECK(luna_physics_ragdoll_get(app, doll, &json) == LUNA_OK);
    CHECK(strstr((const char *)json.ptr, "\"drive\":\"kinematic\"") != NULL);
    CHECK(luna_buf_free(&json) == LUNA_OK);
    CHECK(luna_physics_hair_get(app, head, &json) == LUNA_OK);
    CHECK(strstr((const char *)json.ptr, "\"strands\":16") != NULL);
    CHECK(luna_buf_free(&json) == LUNA_OK);

    /* The saved state holds the hair: restored, it continues from the saved frame count. */
    int saved_frames = hair_frames(app, head);
    LunaBuf state = {0};
    CHECK(luna_physics_save_state(app, &state) == LUNA_OK && state.len > 0);
    for (int i = 0; i < 5; i++) CHECK(luna_app_update(app) == LUNA_OK);
    CHECK(luna_physics_restore_state(app, state.ptr, state.len) == LUNA_OK);
    CHECK(luna_buf_free(&state) == LUNA_OK);
    CHECK(luna_app_update(app) == LUNA_OK);
    /* Without a GPU the hair is never simulated and counts no frames. */
    CHECK(hair_frames(app, head) == (saved_frames ? saved_frames + 1 : 0));
    uint32_t pair[2] = {0, 1}, filter = 0;
    CHECK(luna_physics_add_group_filter(app, 2, pair, 1, &filter) == LUNA_OK);
    CHECK(luna_physics_set_layers(app, STR("{\"disable\": [1, 1]}")) == LUNA_OK);
    CHECK(luna_physics_remove(app, hinge) == LUNA_OK);
    CHECK(luna_physics_remove(app, doll) == LUNA_OK);
    CHECK(luna_app_destroy(app) == LUNA_OK);
    return 0;
}

/* A text blob dies with its entity, here despawned with its parent; a channel keeps its newest events, read after a cursor. */
static int blobs_and_events(void) {
    LunaApp *app = NULL;
    CHECK(luna_app_create(&app) == LUNA_OK);
    uint32_t text;
    CHECK(luna_blob_register(app, STR("smoke::text"), &text) == LUNA_OK);
    uint64_t e;
    CHECK(luna_entity_spawn(app, NULL, 0, NULL, 0, &e) == LUNA_OK);
    CHECK(luna_blob_set(app, e, text, (const uint8_t *)"hi", 2) == LUNA_OK);
    const uint8_t *bytes;
    size_t len;
    CHECK(luna_blob_get(app, e, text, &bytes, &len) == LUNA_OK);
    CHECK(len == 2 && memcmp(bytes, "hi", 2) == 0);
    uint64_t parent;
    CHECK(luna_entity_spawn(app, NULL, 0, NULL, 0, &parent) == LUNA_OK);
    CHECK(luna_entity_attach(app, e, parent, 0) == LUNA_OK);
    CHECK(luna_entity_attach(app, parent, e, 0) == LUNA_ERR_INVALID);
    CHECK(luna_entity_despawn(app, parent) == LUNA_OK);
    CHECK(luna_blob_get(app, e, text, &bytes, &len) == LUNA_ERR_NOT_FOUND);
    CHECK(luna_entity_detach(app, e) == LUNA_ERR_NOT_FOUND);

    const char *hit = "{\"record\":{\"name\":\"smoke::Hit\",\"size\":4,\"align\":4,\"fields\":["
                      "{\"name\":\"damage\",\"offset\":0,\"kind\":\"u32\"}]},"
                      "\"capacity\":2,\"payload_bytes\":64}";
    uint32_t ch, found;
    CHECK(luna_events_register(app, STR(hit), &ch) == LUNA_OK);
    CHECK(luna_events_channel(app, STR("smoke::Hit"), &found) == LUNA_OK && found == ch);
    uint64_t cursor = 0, seq = 0;
    for (uint32_t damage = 1; damage <= 3; damage++) {
        CHECK(luna_events_send(app, ch, (const uint8_t *)&damage, sizeof damage,
                               (const uint8_t *)"ouch", damage == 3 ? 4 : 0, &seq) == LUNA_OK);
    }
    CHECK(seq == 2);
    LunaBuf out = {0};
    size_t count = 0;
    CHECK(luna_events_read2(app, ch, &cursor, &out, &count) == LUNA_OK);
    CHECK(count == 2 && cursor == 3);
    const uint8_t *at = out.ptr;
    LunaEventHeader2 h;
    uint32_t damage;
    memcpy(&h, at, sizeof h);
    memcpy(&damage, at + sizeof h, sizeof damage);
    CHECK(h.seq == 1 && h.record_len == 4 && h.payload_len == 0 && damage == 2);
    at += (sizeof h + h.record_len + h.payload_len + 7) / 8 * 8;
    memcpy(&h, at, sizeof h);
    memcpy(&damage, at + sizeof h, sizeof damage);
    CHECK(h.seq == 2 && damage == 3 && h.payload_len == 4);
    CHECK(memcmp(at + sizeof h + h.record_len, "ouch", 4) == 0);
    CHECK(luna_buf_free(&out) == LUNA_OK);

    uint64_t kept;
    CHECK(luna_entity_spawn(app, NULL, 0, NULL, 0, &kept) == LUNA_OK);
    CHECK(luna_blob_set(app, kept, text, (const uint8_t *)"hi", 2) == LUNA_OK);
    LunaBuf snap = {0};
    CHECK(luna_registry_snapshot(app, true, &snap) == LUNA_OK && snap.len > 0);
    CHECK(luna_entity_despawn(app, kept) == LUNA_OK);
    CHECK(luna_registry_restore(app, snap.ptr, snap.len, false) == LUNA_OK);
    CHECK(luna_blob_get(app, kept, text, &bytes, &len) == LUNA_OK && len == 2);
    CHECK(luna_registry_restore(app, snap.ptr, 3, false) == LUNA_ERR_INVALID);
    CHECK(luna_buf_free(&snap) == LUNA_OK);
    CHECK(luna_app_destroy(app) == LUNA_OK);
    return 0;
}

int main(void) {
    if (physics() != 0) return 1;
    if (physics_objects() != 0) return 1;
    if (blobs_and_events() != 0) return 1;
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

    CHECK(luna_app_add_module(app, STR("luna.nope")) == LUNA_ERR_NOT_FOUND);
    CHECK(luna_app_add_module(app, STR("luna.logic")) == LUNA_OK);
    const char *manifest = "{\"name\":\"c.smoke\",\"version\":\"1.2.0\","
                           "\"requires\":[{\"name\":\"luna.logic\",\"version\":\"*\"}]}";
    CHECK(luna_module_begin_manifest(app, STR(manifest)) == LUNA_OK);
    const char *system = "{\"name\":\"integrate\",\"stage\":\"update\",\"parallel\":true,"
                         "\"labels\":[\"smoke.integrate\"],\"terms\":["
                         "{\"access\":\"write\",\"component\":\"smoke::Pos\"},"
                         "{\"access\":\"read\",\"component\":\"smoke::Vel\"}]}";
    uint64_t sys;
    CHECK(luna_system_register(app, STR(system), integrate, NULL, &sys) == LUNA_OK);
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

    /* A system that returns an error faults its module; the others keep running. */
    CHECK(luna_module_begin(app, STR("c.failing")) == LUNA_OK);
    const char *failing = "{\"name\":\"fail\",\"terms\":[{\"access\":\"entity\"}]}";
    CHECK(luna_system_register(app, STR(failing), fail, NULL, &sys) == LUNA_OK);
    CHECK(luna_module_end(app) == LUNA_OK);
    CHECK(luna_app_update(app) == LUNA_OK);
    CHECK(luna_module_list(app, &out) == LUNA_OK);
    const char *failed = strstr((const char *)out.ptr, "\"name\":\"c.failing\"");
    CHECK(failed && strstr(failed, "\"faulted\""));
    luna_buf_free(&out);

    CHECK(luna_capability_invoke(app, STR("no.such"), NULL, 0, &out) == LUNA_ERR_NOT_FOUND);
    LunaBuf err = {0};
    CHECK(luna_last_error(&err) == LUNA_OK && strstr((const char *)err.ptr, "no.such"));
    luna_buf_free(&err);

    CHECK(luna_app_destroy(app) == LUNA_OK);
    puts("smoke ok");
    return 0;
}
