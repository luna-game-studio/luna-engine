/* A C module with a drawn widget and a composition containing a basic button.
 * Run with the MCP bridge's port. A byte on stdin asks it to check its observations and exit. */
#define _POSIX_C_SOURCE 199309L

#include <assert.h>
#include <inttypes.h>
#include <poll.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

#include "luna.h"

#define STR(s) s, sizeof(s) - 1
#define BYTES(s) (const uint8_t *)(s), sizeof(s) - 1
#define UI "luna-ui::"
#define C_DATA "game-c-widget::"

typedef struct {
    uint64_t seq, frame;
    uint32_t kind, cause;
    uint64_t source, item, other;
    int64_t i[2];
    double f[4];
} UiEvent;

typedef struct {
    uint64_t source, item, other;
    uint32_t kind, cause;
    int64_t i[2];
    double f[4];
} UiEmitRequest;

typedef struct { uint64_t source; uint32_t kind, cause; } EventQueue;
typedef struct { uint64_t node, source; uint32_t blob; } DrawSet;
typedef struct { uint64_t node; uint32_t item, theme_type; uint8_t data_type; } ThemeResolve;
typedef struct { float color[4]; int32_t value; uint64_t entity; } ThemeResolved;

typedef struct {
    uint64_t custom, assembled, cursor;
    uint32_t count, part, events, emit, queue;
    uint32_t input, pressed, activated, composition, changed;
} Widgets;

static void check(LunaStatus status, const char *expression) {
    if (status == LUNA_OK) return;
    LunaBuf error;
    luna_last_error(&error);
    fprintf(stderr, "%s returned %d: %s\n", expression, status, (const char *)error.ptr);
    luna_buf_free(&error);
    exit(1);
}

#define CHECK(expression) check((expression), #expression)

static uint32_t symbol(LunaApp *app, const char *name) {
    uint32_t id;
    CHECK(luna_symbol_intern(app, name, strlen(name), &id));
    return id;
}

static uint32_t component(LunaApp *app, const char *name) {
    uint32_t id;
    CHECK(luna_component_id(app, name, strlen(name), &id));
    return id;
}

static uint32_t channel(LunaApp *app, const char *name) {
    uint32_t id;
    CHECK(luna_events_channel(app, name, strlen(name), &id));
    return id;
}

static void set(LunaApp *app, uint64_t entity, const char *name, const char *json) {
    CHECK(luna_entity_set_json(app, entity, component(app, name), json, strlen(json)));
}

static LunaStatus respond(Widgets *ui, LunaCommands *cmd, const UiEvent *ev,
                          const uint8_t *payload, size_t payload_len) {
    uint32_t flags;
    uint64_t root;
    if (ev->kind == ui->input && ev->source == ui->custom && ev->i[0] == 11
            && payload_len >= 4 * sizeof flags) {
        memcpy(&flags, payload + 3 * sizeof flags, sizeof flags);
        if ((flags & 16) != 0) return LUNA_OK;
        root = ev->source;
    } else if (ev->kind == ui->pressed) {
        const uint8_t *part;
        size_t len;
        LunaStatus status = luna_commands_get(cmd, ev->source, ui->part, &part, &len);
        if (status == LUNA_ERR_NOT_FOUND) return LUNA_OK;
        if (status != LUNA_OK) return status;
        assert(len >= sizeof root);
        memcpy(&root, part, sizeof root);
        if (root != ui->assembled) return LUNA_OK;
    } else {
        return LUNA_OK;
    }

    const uint8_t *old;
    size_t len;
    LunaStatus status = luna_commands_get(cmd, root, ui->count, &old, &len);
    if (status != LUNA_OK) return status;
    uint32_t count;
    memcpy(&count, old, sizeof count);
    ++count;
    status = luna_commands_insert(cmd, root, ui->count, (const uint8_t *)&count, sizeof count);
    if (status != LUNA_OK) return status;
    UiEmitRequest request = {
        .source = root,
        .item = ev->source == root ? 0 : ev->source,
        .kind = root == ui->custom ? ui->activated : ui->composition,
        .cause = ev->cause,
        .i = {count, 0},
    };
    status = luna_commands_send_event(cmd, ui->emit, (const uint8_t *)&request, sizeof request,
                                      BYTES("click"));
    if (status != LUNA_OK) return status;
    EventQueue queued = {.source = root, .kind = ui->changed, .cause = ev->cause};
    for (int repeat = 0; repeat < 2 && status == LUNA_OK; ++repeat) {
        status = luna_commands_send_event(cmd, ui->queue, (const uint8_t *)&queued, sizeof queued,
                                          NULL, 0);
    }
    return status;
}

static LunaStatus update(void *user, const LunaChunk *chunk, LunaCommands *cmd) {
    (void)chunk;
    Widgets *ui = user;
    LunaBuf buf;
    size_t count;
    LunaStatus status = luna_commands_read_events(cmd, ui->events, &ui->cursor, &buf, &count);
    if (status != LUNA_OK) return status;
    const uint8_t *p = buf.ptr;
    for (size_t i = 0; i < count && status == LUNA_OK; ++i) {
        LunaEventHeader2 header;
        UiEvent ev;
        memcpy(&header, p, sizeof header);
        assert(header.record_len == sizeof ev);
        memcpy(&ev, p + sizeof header, sizeof ev);
        status = respond(ui, cmd, &ev, p + sizeof header + sizeof ev, header.payload_len);
        p += (sizeof header + header.record_len + header.payload_len + 7) & ~(size_t)7;
    }
    luna_buf_free(&buf);
    return status;
}

static const char MANIFEST[] =
    "{\"module\":{\"name\":\"game.c_widget\",\"version\":\"0.1.0\","
    "\"grants\":{\"registry_write\":[\"luna.ui\"]}},\"requires\":{\"luna.ui\":\"^0.1\"}}";
static const char COUNT[] =
    "{\"name\":\"" C_DATA "ClickCount\",\"size\":4,\"align\":4,"
    "\"fields\":[{\"name\":\"count\",\"offset\":0,\"kind\":\"u32\"}]}";
static const char SYSTEM[] =
    "{\"name\":\"game.c_widget.click\",\"stage\":\"update\","
    "\"terms\":[{\"access\":\"read\",\"component\":\"luna-ecs::Time\"}],"
    "\"reads\":[\"" C_DATA "ClickCount\",\"" UI "UiPart\"],"
    "\"writes\":[\"" C_DATA "ClickCount\"],\"reads_events\":[\"" UI "UiEvent\"],"
    "\"sends\":[\"" UI "UiEmitRequest\",\"" UI "EventQueue\"]}";

static void build_widgets(LunaApp *app, Widgets *ui) {
    CHECK(luna_module_begin_manifest(app, STR(MANIFEST)));
    CHECK(luna_component_register(app, STR(COUNT), &ui->count));
    ui->part = component(app, UI "UiPart");
    ui->events = channel(app, UI "UiEvent");
    ui->emit = channel(app, UI "UiEmitRequest");
    ui->queue = channel(app, UI "EventQueue");
    ui->input = symbol(app, "input");
    ui->pressed = symbol(app, "pressed");
    ui->activated = symbol(app, "c.clicked");
    ui->composition = symbol(app, "c.assembled.clicked");
    ui->changed = symbol(app, "c.count_changed");
    uint64_t system_id;
    CHECK(luna_system_register(app, STR(SYSTEM), update, ui, &system_id));
    CHECK(luna_module_end(app));

    uint32_t kind = symbol(app, "game.c_widget.badge");
    uint32_t ids[] = {component(app, UI "UiKindDef"), component(app, UI "UiInputLog"), ui->count};
    uint32_t defaults[] = {kind, 0};
    uint64_t def;
    CHECK(luna_entity_spawn(app, ids, 3, (const uint8_t *)defaults, sizeof defaults, &def));
    set(app, def, UI "UiMouse", "{\"filter\":0}");
    CHECK(luna_ui_spawn(app, STR("game.c_widget.badge"), 0,
                         STR("{\"UiPlace\":{\"offsets\":[10,10,90,50]}}"), &ui->custom));
    uint32_t text, commands, draw;
    CHECK(luna_blob_register(app, STR(UI "text"), &text));
    CHECK(luna_blob_register(app, STR(C_DATA "drawing"), &commands));
    CHECK(luna_blob_register(app, STR(UI "draw"), &draw));
    CHECK(luna_blob_set(app, ui->custom, text, BYTES("C custom")));
    ThemeResolve find = {.node = ui->custom, .item = symbol(app, "font_size"), .data_type = 3};
    ThemeResolved theme = {0};
    CHECK(luna_api_call(app, STR("luna.ui.api.v1"), 8,
                        (const uint8_t *)&find, sizeof find, (uint8_t *)&theme, sizeof theme));
    assert(theme.value == 16);
    CHECK(luna_blob_set(app, ui->custom, commands,
        BYTES("[{\"op\":\"rect\",\"rect\":[0,0,80,40],\"color\":[0.2,0.4,0.8,1],"
              "\"filled\":true,\"width\":-1,\"aa\":false}]")));
    DrawSet encode = {.node = ui->custom, .source = ui->custom, .blob = commands};
    CHECK(luna_api_call(app, STR("luna.ui.api.v1"), 5,
                        (const uint8_t *)&encode, sizeof encode, NULL, 0));
    const uint8_t *encoded;
    size_t length;
    CHECK(luna_blob_get(app, ui->custom, draw, &encoded, &length));
    assert(length > 0 && encoded != NULL);

    CHECK(luna_ui_spawn(app, STR("control"), 0, STR("{\"UiPlace\":{\"offsets\":[10,70,90,110]}}"),
                         &ui->assembled));
    set(app, ui->assembled, C_DATA "ClickCount", "{\"count\":0}");
    uint64_t button;
    CHECK(luna_ui_spawn(app, STR("button"), ui->assembled,
                         STR("{\"UiPlace\":{\"offsets\":[0,0,80,40]}}"), &button));
    CHECK(luna_blob_set(app, button, text, BYTES("C assembled")));
    char part[128];
    snprintf(part, sizeof part, "{\"owner\":%" PRIu64 ",\"part\":%u}",
             ui->assembled, symbol(app, "activate"));
    set(app, button, UI "UiPart", part);
}

static void observe(LunaApp *app, const Widgets *ui) {
    unsigned seen[] = {0, 0}, queued[] = {0, 0};
    uint64_t cursor = 0;
    LunaBuf buf;
    size_t count;
    CHECK(luna_events_read(app, ui->events, &cursor, &buf, &count));
    const uint8_t *p = buf.ptr;
    for (size_t i = 0; i < count; ++i) {
        LunaEventHeader header;
        UiEvent ev;
        memcpy(&header, p, sizeof header);
        assert(header.record_len == sizeof ev);
        memcpy(&ev, p + sizeof header, sizeof ev);
        if (ev.kind == ui->activated || ev.kind == ui->composition) {
            unsigned which = ev.kind == ui->composition ? 1 : 0;
            assert(ev.seq == header.seq && ev.frame > 0 && ev.cause == 5 && ev.i[0] == 1);
            assert(ev.source == (which == 0 ? ui->custom : ui->assembled));
            assert(header.payload_len == 5 && memcmp(p + sizeof header + sizeof ev, "click", 5) == 0);
            ++seen[which];
        }
        if (ev.kind == ui->changed) {
            assert(ev.cause == 5 && header.payload_len == 0);
            assert(ev.source == ui->custom || ev.source == ui->assembled);
            ++queued[ev.source == ui->assembled ? 1 : 0];
        }
        p += (sizeof header + header.record_len + header.payload_len + 7) & ~(size_t)7;
    }
    CHECK(luna_buf_free(&buf));
    const uint64_t roots[] = {ui->custom, ui->assembled};
    for (unsigned i = 0; i < 2; ++i) {
        assert(seen[i] == 1 && queued[i] == 1);
        LunaUiRect rect;
        CHECK(luna_ui_rect(app, roots[i], &rect));
        assert(rect.size[0] == 80 && rect.size[1] == 40);
    }
}

int main(int argc, char **argv) {
    assert(argc == 2);
    unsigned long port = strtoul(argv[1], NULL, 10);
    assert(port > 0 && port <= UINT16_MAX);
    LunaApp *app;
    CHECK(luna_app_create(&app));
    CHECK(luna_ui_add_module(app));
    CHECK(luna_platform_add_module(app));
    CHECK(luna_app_add_module(app, STR("luna.script")));
    CHECK(luna_agent_link_add_module(app, (uint16_t)port));
    uint64_t platform, scripts;
    CHECK(luna_singleton_get(app, STR("luna.platform"), &platform));
    CHECK(luna_singleton_get(app, STR("luna.script"), &scripts));
    set(app, platform, "luna-platform-module::Window", "{\"width\":320,\"height\":160,\"scale\":1}");
    set(app, scripts, "luna-script::ScriptSettings", "{\"eval\":1}");

    Widgets ui = {0};
    build_widgets(app, &ui);
    struct pollfd ready = {.fd = 0, .events = POLLIN};
    struct timespec frame = {.tv_nsec = 1000000L};
    while (poll(&ready, 1, 0) == 0) {
        CHECK(luna_platform_step(app, 1.0f / 60.0f));
        nanosleep(&frame, NULL);
    }
    observe(app, &ui);
    CHECK(luna_app_destroy(app));
}
