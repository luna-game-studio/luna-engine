/* A hot module supplies the badge's intrinsic minimum and the row's child slots. */
#include "luna_host.h"

#include <stddef.h>
#include <string.h>

#define TEXT(s) (const uint8_t *)(s), (sizeof(s) - 1)
#define TRY(call) \
    do { \
        int32_t status = (call); \
        if (status != LUNA_OK) return status; \
    } while (0)

#define CALLBACKS "game.c_layout.callbacks.v1"
#define BADGE "game.c_layout.badge"
#define ROW "game.c_layout.row"

enum { MEASURE_BADGE, MEASURE_ROW, ROW_SLOT };

typedef struct {
    uint32_t kind, api, entry;
    uint8_t height_for_width;
    uint8_t padding[3];
} UiMeasureDef;

typedef struct {
    uint32_t arranger, api, measure, slot;
} UiArrangerDef;

typedef struct {
    uint64_t node;
    float width;
} MeasureInput;

typedef struct {
    float min[2];
} MeasureOutput;

typedef struct {
    uint64_t node;
    float size[2], max[2];
    uint32_t count, index;
    uint8_t rtl, propagate_max;
} ArrangeInput;

typedef struct {
    float min[2], desired[2];
} ArrangeMeasure;

typedef struct {
    float position[2], size[2];
} UiRect;

typedef struct {
    uint64_t node;
    uint32_t index;
    uint32_t padding;
} LayoutChild;

typedef struct {
    uint64_t child;
    float min[2], desired[2], max[2], anchors[4], offsets[4], custom_min[2], custom_max[2];
    float stretch_ratio;
    uint8_t grow[2], size_flags[2], propagate_max, layout_dir;
} LayoutChildData;

_Static_assert(sizeof(LayoutChild) == 16 && sizeof(LayoutChildData) == 96 &&
               offsetof(LayoutChildData, min) == 8, "luna.ui.layout.v1 child records");

#define FIELD(name, kind, offset, count) \
    "{\"name\":\"" #name "\",\"kind\":\"" #kind "\",\"offset\":" #offset ",\"count\":" #count "}"
#define RECORD(name, size, align, fields) \
    "{\"name\":\"" #name "\",\"size\":" #size ",\"align\":" #align ",\"fields\":[" fields "]}"
#define ENTRY(name, input, output) \
    "{\"name\":\"" #name "\",\"since\":0,\"thread\":\"chunk\",\"input\":" input ",\"output\":" output "}"

#define ARRANGE_INPUT RECORD(ArrangeInput, 40, 8, \
    FIELD(node, entity, 0, 1) "," FIELD(size, f32, 8, 2) "," FIELD(max, f32, 16, 2) "," \
    FIELD(count, u32, 24, 1) "," FIELD(index, u32, 28, 1) "," \
    FIELD(rtl, bool, 32, 1) "," FIELD(propagate_max, bool, 33, 1))

static const char callbacks[] =
    "{\"api\":{\"name\":\"" CALLBACKS "\",\"minor\":0},\"functions\":["
    ENTRY(measure_badge,
          RECORD(MeasureInput, 16, 8, FIELD(node, entity, 0, 1) "," FIELD(width, f32, 8, 1)),
          RECORD(MeasureOutput, 8, 4, FIELD(min, f32, 0, 2))) ","
    ENTRY(measure_row, ARRANGE_INPUT,
          RECORD(ArrangeMeasure, 16, 4, FIELD(min, f32, 0, 2) "," FIELD(desired, f32, 8, 2))) ","
    ENTRY(row_slot, ARRANGE_INPUT,
          RECORD(UiRect, 16, 4, FIELD(position, f32, 0, 2) "," FIELD(size, f32, 8, 2)))
    "]}";

static const LunaHostV2 *host;
static uint32_t layout;

uint32_t luna_module_abi(void) {
    return LUNA_ABI_VERSION;
}

int32_t luna_module_load(const LunaHostV2 *table, uint64_t ctx) {
    host = table;
    TRY(host->use_api(ctx, TEXT("luna.ui.layout.v1"), 0, &layout));
    TRY(host->provide_api(ctx, TEXT(callbacks), 0));
    return host->register_capability(ctx, TEXT(
        "{\"id\":\"game.c_layout.register\",\"effects\":\"mutating\","
        "\"summary\":\"Registers the badge measure and row arranger.\"}"), 0);
}

int32_t luna_module_unload(void) {
    return LUNA_OK;
}

int32_t luna_module_run_chunk(uint32_t system, uint64_t run, uint32_t len,
                              const uint64_t *entities, uint8_t *const *columns,
                              uint32_t column_count) {
    (void)system;
    (void)run;
    (void)len;
    (void)entities;
    (void)columns;
    (void)column_count;
    return LUNA_NOT_FOUND;
}

int32_t luna_module_invoke(uint32_t capability, uint64_t run,
                           const uint8_t *args, uint32_t args_len) {
    (void)args;
    (void)args_len;
    if (capability != 0) return LUNA_NOT_FOUND;
    uint32_t ids[2], kind, api, arranger;
    TRY(host->component_id(run, TEXT("luna-ui::UiMeasureDef"), &ids[0]));
    TRY(host->component_id(run, TEXT("luna-ui::UiArrangerDef"), &ids[1]));
    TRY(host->symbol_intern(run, TEXT(BADGE), &kind));
    TRY(host->symbol_intern(run, TEXT(CALLBACKS), &api));
    TRY(host->symbol_intern(run, TEXT(ROW), &arranger));
    const struct {
        UiMeasureDef measure;
        UiArrangerDef arranger;
    } definitions = {
        .measure = { .kind = kind, .api = api, .entry = MEASURE_BADGE },
        .arranger = { .arranger = arranger, .api = api, .measure = MEASURE_ROW, .slot = ROW_SLOT },
    };
    uint64_t entity;
    return host->spawn_entity(run, ids, 2, (const uint8_t *)&definitions,
                              sizeof definitions, &entity);
}

static int32_t reply(uint8_t *output, uint32_t cap, const void *record, size_t len) {
    if (cap < len) return LUNA_INVALID;
    memcpy(output, record, len);
    return LUNA_OK;
}

int32_t luna_module_api_call(uint32_t api, uint32_t entry, uint64_t run,
                             const uint8_t *bytes, uint32_t len,
                             uint8_t *output, uint32_t cap) {
    if (api != 0) return LUNA_NOT_FOUND;
    if (entry == MEASURE_BADGE) {
        MeasureInput input;
        if (len != sizeof input) return LUNA_INVALID;
        memcpy(&input, bytes, sizeof input);
        if (input.node == 0) return LUNA_INVALID;
        const MeasureOutput measure = { .min = { 28.0f, 7.0f } };
        return reply(output, cap, &measure, sizeof measure);
    }

    if (entry != MEASURE_ROW && entry != ROW_SLOT) return LUNA_NOT_FOUND;
    ArrangeInput input;
    if (len != sizeof input) return LUNA_INVALID;
    memcpy(&input, bytes, sizeof input);
    ArrangeMeasure row = {0};
    for (uint32_t index = 0; index < input.count; ++index) {
        const LayoutChild query = { .node = input.node, .index = index };
        LayoutChildData child;
        TRY(host->api_call(run, layout, 0, (const uint8_t *)&query, sizeof query,
                           (uint8_t *)&child, sizeof child));
        if (entry == ROW_SLOT && index == input.index) {
            const UiRect slot = {
                .position = { row.min[0], 0.0f },
                .size = { child.min[0], input.size[1] },
            };
            return reply(output, cap, &slot, sizeof slot);
        }
        row.min[0] += child.min[0];
        if (child.min[1] > row.min[1]) row.min[1] = child.min[1];
    }
    if (entry == ROW_SLOT) return LUNA_NOT_FOUND;
    row.desired[0] = row.min[0];
    row.desired[1] = row.min[1];
    return reply(output, cap, &row, sizeof row);
}
