/*
 * OSmund Bloodlang Wayland Compositor — Thin C Protocol Bridge
 *
 * Responsibilities (strictly wire/protocol marshaling only):
 *  - libwayland-server display, socket, wl_compositor, wl_shm, wl_seat, wl_output
 *  - xdg_wm_base / xdg_surface / xdg_toplevel (generated from Freedesktop xdg-shell.xml)
 *  - xkbcommon GB keymap creation and modifier tracking
 *  - SHM buffer pixel copy into Blood-owned ARGB8888 framebuffer
 *  - Optional nested libwayland-client output backend
 *
 * All tiling layout, focus/workspace logic, keybindings, theme gradients,
 * border rendering, and compositor state live in Bloodlang (src/ modules).
 */

#include "wl_bridge.h"

#include <errno.h>
#include <fcntl.h>
#include <signal.h>
#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/syscall.h>
#include <time.h>
#include <unistd.h>

#include <wayland-client.h>
#include <wayland-server.h>
#include <xkbcommon/xkbcommon.h>

#include "xdg-shell-client-protocol.h"
#include "xdg-shell-server-protocol.h"

#define OSW_EVENT_QUEUE_CAP 256
#define OSW_MAX_WINDOWS     128
#define OSW_MAX_KEYBOARDS   64
#define OSW_MAX_FRAME_CBS   64

typedef struct OswSurface {
    OswContext *ctx;
    struct wl_resource *resource;
    struct wl_resource *pending_buffer;
    struct wl_resource *current_buffer;
    struct wl_resource *pending_frame_cbs[OSW_MAX_FRAME_CBS];
    uint32_t pending_frame_cb_count;
    struct wl_resource *active_frame_cbs[OSW_MAX_FRAME_CBS];
    uint32_t active_frame_cb_count;
    int32_t buf_w;
    int32_t buf_h;
    uint32_t win_id;
    bool has_toplevel;
    bool initial_commit_done;
} OswSurface;

typedef struct OswWindow {
    bool active;
    uint32_t win_id;
    OswSurface *surface;
    struct wl_resource *xdg_surface_res;
    struct wl_resource *xdg_toplevel_res;
    struct wl_client *client;
    char title[128];
    char app_id[128];
    uint32_t last_configure_serial;
    bool acked_configure;
} OswWindow;

typedef struct OswNested {
    bool enabled;
    struct wl_display *display;
    struct wl_registry *registry;
    struct wl_compositor *compositor;
    struct wl_shm *shm;
    struct xdg_wm_base *wm_base;
    struct wl_seat *seat;
    struct wl_keyboard *keyboard;
    struct wl_pointer *pointer;
    struct wl_surface *surface;
    struct xdg_surface *xdg_surface;
    struct xdg_toplevel *xdg_toplevel;
    struct wl_event_source *fd_source;

    struct wl_shm_pool *pool;
    struct wl_buffer *buffer;
    uint32_t *pixels;
    size_t pool_size;
    int32_t buf_w;
    int32_t buf_h;
    int32_t pointer_x;
    int32_t pointer_y;
    bool configured;
    bool closed;

    struct xkb_state *xkb_state;
    uint32_t mods;
} OswNested;

struct OswContext {
    uint32_t backend_mode;
    int32_t width;
    int32_t height;
    char socket_name[128];

    struct wl_display *display;
    struct wl_event_loop *loop;

    struct wl_global *compositor_global;
    struct wl_global *subcompositor_global;
    struct wl_global *data_device_mgr_global;
    struct wl_global *xdg_wm_base_global;
    struct wl_global *seat_global;
    struct wl_global *output_global;

    struct xkb_context *xkb_ctx;
    struct xkb_keymap *xkb_keymap;
    char *keymap_str;
    size_t keymap_size;

    OswWindow windows[OSW_MAX_WINDOWS];
    uint32_t next_win_id;
    uint32_t focused_win_id;

    struct wl_resource *keyboards[OSW_MAX_KEYBOARDS];
    uint32_t keyboard_count;

    OswEvent queue[OSW_EVENT_QUEUE_CAP];
    uint32_t q_head;
    uint32_t q_tail;
    uint32_t q_count;

    OswNested nested;
};

static volatile sig_atomic_t g_sig_quit = 0;

static void osw_signal_handler(int sig) {
    (void)sig;
    g_sig_quit = 1;
}

uint64_t osw_monotonic_ms(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (uint64_t)ts.tv_sec * 1000ull + (uint64_t)(ts.tv_nsec / 1000000ull);
}

static void osw_push_event(OswContext *ctx, OswEvent ev) {
    if (!ctx) return;
    if (ctx->q_count >= OSW_EVENT_QUEUE_CAP) {
        /* Drop oldest to avoid deadlock under burst */
        ctx->q_head = (ctx->q_head + 1) % OSW_EVENT_QUEUE_CAP;
        ctx->q_count--;
    }
    ctx->queue[ctx->q_tail] = ev;
    ctx->q_tail = (ctx->q_tail + 1) % OSW_EVENT_QUEUE_CAP;
    ctx->q_count++;
}

static OswWindow *osw_find_window(OswContext *ctx, uint32_t win_id) {
    if (!ctx || win_id == 0) return NULL;
    for (uint32_t i = 0; i < OSW_MAX_WINDOWS; i++) {
        if (ctx->windows[i].active && ctx->windows[i].win_id == win_id) {
            return &ctx->windows[i];
        }
    }
    return NULL;
}

static OswWindow *osw_alloc_window(OswContext *ctx) {
    for (uint32_t i = 0; i < OSW_MAX_WINDOWS; i++) {
        if (!ctx->windows[i].active) {
            memset(&ctx->windows[i], 0, sizeof(OswWindow));
            ctx->windows[i].active = true;
            ctx->windows[i].win_id = ++ctx->next_win_id;
            return &ctx->windows[i];
        }
    }
    return NULL;
}

static int osw_create_shm_fd(size_t size) {
    int fd = -1;
#ifdef __NR_memfd_create
    fd = (int)syscall(__NR_memfd_create, "osmund-wm-blood", (unsigned int)0x0001u /* MFD_CLOEXEC */);
#endif
    if (fd < 0) {
        char tmpl[] = "/tmp/osmund-wm-blood-XXXXXX";
        fd = mkstemp(tmpl);
        if (fd >= 0) unlink(tmpl);
    }
    if (fd < 0) return -1;
    if (ftruncate(fd, (off_t)size) < 0) {
        close(fd);
        return -1;
    }
    return fd;
}

/* =========================== wl_region =========================== */

static void region_destroy(struct wl_client *client, struct wl_resource *resource) {
    wl_resource_destroy(resource);
}
static void region_add(struct wl_client *client, struct wl_resource *resource,
                       int32_t x, int32_t y, int32_t w, int32_t h) {}
static void region_subtract(struct wl_client *client, struct wl_resource *resource,
                            int32_t x, int32_t y, int32_t w, int32_t h) {}

static const struct wl_region_interface g_region_iface = {
    .destroy  = region_destroy,
    .add      = region_add,
    .subtract = region_subtract,
};

/* =========================== wl_surface =========================== */

static void surface_destroy_cb(struct wl_resource *resource) {
    OswSurface *s = wl_resource_get_user_data(resource);
    if (!s) return;
    OswWindow *w = osw_find_window(s->ctx, s->win_id);
    if (w) {
        w->surface = NULL;
    }
    free(s);
}

static void surface_destroy(struct wl_client *client, struct wl_resource *resource) {
    wl_resource_destroy(resource);
}

static void surface_attach(struct wl_client *client, struct wl_resource *resource,
                           struct wl_resource *buffer, int32_t x, int32_t y) {
    OswSurface *s = wl_resource_get_user_data(resource);
    if (!s) return;
    s->pending_buffer = buffer;
}

static void surface_damage(struct wl_client *client, struct wl_resource *resource,
                           int32_t x, int32_t y, int32_t w, int32_t h) {}

static void frame_cb_destroy(struct wl_resource *resource) {
    /* Cleanup handled lazily on flush */
}

static void surface_frame(struct wl_client *client, struct wl_resource *resource,
                          uint32_t callback_id) {
    OswSurface *s = wl_resource_get_user_data(resource);
    struct wl_resource *cb = wl_resource_create(client, &wl_callback_interface, 1, callback_id);
    if (!cb) {
        wl_client_post_no_memory(client);
        return;
    }
    wl_resource_set_implementation(cb, NULL, NULL, frame_cb_destroy);
    if (s && s->pending_frame_cb_count < OSW_MAX_FRAME_CBS) {
        s->pending_frame_cbs[s->pending_frame_cb_count++] = cb;
    } else {
        wl_callback_send_done(cb, (uint32_t)osw_monotonic_ms());
        wl_resource_destroy(cb);
    }
}

static void surface_set_opaque_region(struct wl_client *client, struct wl_resource *resource,
                                      struct wl_resource *region) {}
static void surface_set_input_region(struct wl_client *client, struct wl_resource *resource,
                                     struct wl_resource *region) {}
static void surface_set_buffer_transform(struct wl_client *client, struct wl_resource *resource,
                                         int32_t transform) {}
static void surface_set_buffer_scale(struct wl_client *client, struct wl_resource *resource,
                                     int32_t scale) {}
static void surface_damage_buffer(struct wl_client *client, struct wl_resource *resource,
                                  int32_t x, int32_t y, int32_t w, int32_t h) {}
static void surface_offset(struct wl_client *client, struct wl_resource *resource,
                           int32_t x, int32_t y) {}

static void surface_commit(struct wl_client *client, struct wl_resource *resource) {
    OswSurface *s = wl_resource_get_user_data(resource);
    if (!s || !s->ctx) return;

    if (s->pending_buffer) {
        if (s->current_buffer && s->current_buffer != s->pending_buffer) {
            wl_buffer_send_release(s->current_buffer);
        }
        s->current_buffer = s->pending_buffer;
        s->pending_buffer = NULL;

        struct wl_shm_buffer *shm = wl_shm_buffer_get(s->current_buffer);
        if (shm) {
            s->buf_w = wl_shm_buffer_get_width(shm);
            s->buf_h = wl_shm_buffer_get_height(shm);
        }
    }

    /* Move pending frame callbacks to active list */
    for (uint32_t i = 0; i < s->pending_frame_cb_count; i++) {
        if (s->active_frame_cb_count < OSW_MAX_FRAME_CBS) {
            s->active_frame_cbs[s->active_frame_cb_count++] = s->pending_frame_cbs[i];
        } else {
            wl_callback_send_done(s->pending_frame_cbs[i], (uint32_t)osw_monotonic_ms());
            wl_resource_destroy(s->pending_frame_cbs[i]);
        }
    }
    s->pending_frame_cb_count = 0;

    if (s->has_toplevel && s->win_id != 0) {
        OswEvent ev;
        memset(&ev, 0, sizeof(ev));
        ev.kind = s->initial_commit_done ? OSW_EVT_TOPLEVEL_COMMIT : OSW_EVT_TOPLEVEL_NEW;
        ev.win_id = s->win_id;
        ev.a = s->buf_w;
        ev.b = s->buf_h;
        ev.time_ms = osw_monotonic_ms();
        s->initial_commit_done = true;
        osw_push_event(s->ctx, ev);
    }
}

static const struct wl_surface_interface g_surface_iface = {
    .destroy              = surface_destroy,
    .attach               = surface_attach,
    .damage               = surface_damage,
    .frame                = surface_frame,
    .set_opaque_region    = surface_set_opaque_region,
    .set_input_region     = surface_set_input_region,
    .commit               = surface_commit,
    .set_buffer_transform = surface_set_buffer_transform,
    .set_buffer_scale     = surface_set_buffer_scale,
    .damage_buffer        = surface_damage_buffer,
    .offset               = surface_offset,
};

/* =========================== wl_compositor =========================== */

static void compositor_create_surface(struct wl_client *client,
                                      struct wl_resource *resource,
                                      uint32_t id) {
    OswContext *ctx = wl_resource_get_user_data(resource);
    OswSurface *s = calloc(1, sizeof(OswSurface));
    if (!s) {
        wl_client_post_no_memory(client);
        return;
    }
    s->ctx = ctx;
    s->resource = wl_resource_create(client, &wl_surface_interface,
                                     wl_resource_get_version(resource), id);
    if (!s->resource) {
        free(s);
        wl_client_post_no_memory(client);
        return;
    }
    wl_resource_set_implementation(s->resource, &g_surface_iface, s, surface_destroy_cb);
}

static void compositor_create_region(struct wl_client *client,
                                     struct wl_resource *resource,
                                     uint32_t id) {
    struct wl_resource *res = wl_resource_create(client, &wl_region_interface,
                                                 wl_resource_get_version(resource), id);
    if (!res) {
        wl_client_post_no_memory(client);
        return;
    }
    wl_resource_set_implementation(res, &g_region_iface, NULL, NULL);
}

static const struct wl_compositor_interface g_compositor_iface = {
    .create_surface = compositor_create_surface,
    .create_region  = compositor_create_region,
};

static void bind_compositor(struct wl_client *client, void *data,
                            uint32_t version, uint32_t id) {
    uint32_t v = version < 4 ? version : 4;
    struct wl_resource *res = wl_resource_create(client, &wl_compositor_interface, (int)v, id);
    if (!res) {
        wl_client_post_no_memory(client);
        return;
    }
    wl_resource_set_implementation(res, &g_compositor_iface, data, NULL);
}

/* =========================== wl_subcompositor =========================== */

static void subsurf_destroy(struct wl_client *c, struct wl_resource *r) { wl_resource_destroy(r); }
static void subsurf_set_position(struct wl_client *c, struct wl_resource *r, int32_t x, int32_t y) {}
static void subsurf_place_above(struct wl_client *c, struct wl_resource *r, struct wl_resource *s) {}
static void subsurf_place_below(struct wl_client *c, struct wl_resource *r, struct wl_resource *s) {}
static void subsurf_set_sync(struct wl_client *c, struct wl_resource *r) {}
static void subsurf_set_desync(struct wl_client *c, struct wl_resource *r) {}

static const struct wl_subsurface_interface g_subsurface_iface = {
    .destroy      = subsurf_destroy,
    .set_position = subsurf_set_position,
    .place_above  = subsurf_place_above,
    .place_below  = subsurf_place_below,
    .set_sync     = subsurf_set_sync,
    .set_desync   = subsurf_set_desync,
};

static void subcomp_destroy(struct wl_client *c, struct wl_resource *r) { wl_resource_destroy(r); }
static void subcomp_get_subsurface(struct wl_client *client, struct wl_resource *resource,
                                   uint32_t id, struct wl_resource *surface, struct wl_resource *parent) {
    struct wl_resource *res = wl_resource_create(client, &wl_subsurface_interface, 1, id);
    if (!res) {
        wl_client_post_no_memory(client);
        return;
    }
    wl_resource_set_implementation(res, &g_subsurface_iface, NULL, NULL);
}

static const struct wl_subcompositor_interface g_subcompositor_iface = {
    .destroy        = subcomp_destroy,
    .get_subsurface = subcomp_get_subsurface,
};

static void bind_subcompositor(struct wl_client *client, void *data,
                               uint32_t version, uint32_t id) {
    struct wl_resource *res = wl_resource_create(client, &wl_subcompositor_interface, 1, id);
    if (!res) {
        wl_client_post_no_memory(client);
        return;
    }
    wl_resource_set_implementation(res, &g_subcompositor_iface, data, NULL);
}

/* =========================== wl_data_device_manager =========================== */

static void dd_start_drag(struct wl_client *c, struct wl_resource *r, struct wl_resource *src,
                          struct wl_resource *origin, struct wl_resource *icon, uint32_t serial) {}
static void dd_set_selection(struct wl_client *c, struct wl_resource *r, struct wl_resource *src, uint32_t serial) {}
static void dd_release(struct wl_client *c, struct wl_resource *r) { wl_resource_destroy(r); }

static const struct wl_data_device_interface g_data_device_iface = {
    .start_drag    = dd_start_drag,
    .set_selection = dd_set_selection,
    .release       = dd_release,
};

static void ds_offer(struct wl_client *c, struct wl_resource *r, const char *mime) {}
static void ds_destroy(struct wl_client *c, struct wl_resource *r) { wl_resource_destroy(r); }
static void ds_set_actions(struct wl_client *c, struct wl_resource *r, uint32_t actions) {}

static const struct wl_data_source_interface g_data_source_iface = {
    .offer       = ds_offer,
    .destroy     = ds_destroy,
    .set_actions = ds_set_actions,
};

static void ddm_create_data_source(struct wl_client *client, struct wl_resource *resource, uint32_t id) {
    struct wl_resource *res = wl_resource_create(client, &wl_data_source_interface,
                                                 wl_resource_get_version(resource), id);
    if (res) wl_resource_set_implementation(res, &g_data_source_iface, NULL, NULL);
}

static void ddm_get_data_device(struct wl_client *client, struct wl_resource *resource,
                                uint32_t id, struct wl_resource *seat) {
    struct wl_resource *res = wl_resource_create(client, &wl_data_device_interface,
                                                 wl_resource_get_version(resource), id);
    if (res) wl_resource_set_implementation(res, &g_data_device_iface, NULL, NULL);
}

static const struct wl_data_device_manager_interface g_ddm_iface = {
    .create_data_source = ddm_create_data_source,
    .get_data_device    = ddm_get_data_device,
};

static void bind_data_device_manager(struct wl_client *client, void *data,
                                     uint32_t version, uint32_t id) {
    uint32_t v = version < 3 ? version : 3;
    struct wl_resource *res = wl_resource_create(client, &wl_data_device_manager_interface, (int)v, id);
    if (!res) {
        wl_client_post_no_memory(client);
        return;
    }
    wl_resource_set_implementation(res, &g_ddm_iface, data, NULL);
}

/* =========================== xdg_shell =========================== */

static void xdg_toplevel_destroy_cb(struct wl_resource *resource) {
    OswWindow *w = wl_resource_get_user_data(resource);
    if (!w || !w->active) return;
    OswContext *ctx = w->surface ? w->surface->ctx : NULL;
    uint32_t id = w->win_id;
    w->xdg_toplevel_res = NULL;
    w->active = false;
    if (w->surface) {
        w->surface->has_toplevel = false;
        w->surface->win_id = 0;
    }
    if (ctx) {
        if (ctx->focused_win_id == id) ctx->focused_win_id = 0;
        OswEvent ev;
        memset(&ev, 0, sizeof(ev));
        ev.kind = OSW_EVT_TOPLEVEL_DESTROY;
        ev.win_id = id;
        ev.time_ms = osw_monotonic_ms();
        osw_push_event(ctx, ev);
    }
}

static void srv_xdg_toplevel_destroy(struct wl_client *client, struct wl_resource *resource) {
    wl_resource_destroy(resource);
}

static void srv_xdg_toplevel_set_parent(struct wl_client *c, struct wl_resource *r, struct wl_resource *p) {}

static void srv_xdg_toplevel_set_title(struct wl_client *c, struct wl_resource *r, const char *title) {
    OswWindow *w = wl_resource_get_user_data(r);
    if (w && title) {
        strncpy(w->title, title, sizeof(w->title) - 1);
        w->title[sizeof(w->title) - 1] = '\0';
    }
}

static void srv_xdg_toplevel_set_app_id(struct wl_client *c, struct wl_resource *r, const char *app_id) {
    OswWindow *w = wl_resource_get_user_data(r);
    if (w && app_id) {
        strncpy(w->app_id, app_id, sizeof(w->app_id) - 1);
        w->app_id[sizeof(w->app_id) - 1] = '\0';
    }
}

static void srv_xdg_toplevel_show_window_menu(struct wl_client *c, struct wl_resource *r,
                                              struct wl_resource *s, uint32_t serial, int32_t x, int32_t y) {}
static void srv_xdg_toplevel_move(struct wl_client *c, struct wl_resource *r,
                                  struct wl_resource *s, uint32_t serial) {}
static void srv_xdg_toplevel_resize(struct wl_client *c, struct wl_resource *r,
                                    struct wl_resource *s, uint32_t serial, uint32_t edges) {}
static void srv_xdg_toplevel_set_max_size(struct wl_client *c, struct wl_resource *r, int32_t w, int32_t h) {}
static void srv_xdg_toplevel_set_min_size(struct wl_client *c, struct wl_resource *r, int32_t w, int32_t h) {}
static void srv_xdg_toplevel_set_maximized(struct wl_client *c, struct wl_resource *r) {}
static void srv_xdg_toplevel_unset_maximized(struct wl_client *c, struct wl_resource *r) {}
static void srv_xdg_toplevel_set_fullscreen(struct wl_client *c, struct wl_resource *r, struct wl_resource *o) {}
static void srv_xdg_toplevel_unset_fullscreen(struct wl_client *c, struct wl_resource *r) {}
static void srv_xdg_toplevel_set_minimized(struct wl_client *c, struct wl_resource *r) {}

static const struct xdg_toplevel_interface g_xdg_toplevel_iface = {
    .destroy          = srv_xdg_toplevel_destroy,
    .set_parent       = srv_xdg_toplevel_set_parent,
    .set_title        = srv_xdg_toplevel_set_title,
    .set_app_id       = srv_xdg_toplevel_set_app_id,
    .show_window_menu = srv_xdg_toplevel_show_window_menu,
    .move             = srv_xdg_toplevel_move,
    .resize           = srv_xdg_toplevel_resize,
    .set_max_size     = srv_xdg_toplevel_set_max_size,
    .set_min_size     = srv_xdg_toplevel_set_min_size,
    .set_maximized    = srv_xdg_toplevel_set_maximized,
    .unset_maximized  = srv_xdg_toplevel_unset_maximized,
    .set_fullscreen   = srv_xdg_toplevel_set_fullscreen,
    .unset_fullscreen = srv_xdg_toplevel_unset_fullscreen,
    .set_minimized    = srv_xdg_toplevel_set_minimized,
};

typedef struct OswXdgSurface {
    OswContext *ctx;
    OswSurface *surface;
    struct wl_resource *resource;
    uint32_t win_id;
} OswXdgSurface;

static void xdg_surface_destroy_cb(struct wl_resource *resource) {
    OswXdgSurface *xs = wl_resource_get_user_data(resource);
    if (!xs) return;
    OswWindow *w = osw_find_window(xs->ctx, xs->win_id);
    if (w) {
        w->xdg_surface_res = NULL;
    }
    free(xs);
}

static void srv_xdg_surface_destroy(struct wl_client *c, struct wl_resource *r) {
    wl_resource_destroy(r);
}

static void srv_xdg_surface_get_toplevel(struct wl_client *client,
                                         struct wl_resource *resource,
                                         uint32_t id) {
    OswXdgSurface *xs = wl_resource_get_user_data(resource);
    if (!xs || !xs->ctx || !xs->surface) return;

    OswWindow *w = osw_alloc_window(xs->ctx);
    if (!w) {
        wl_client_post_no_memory(client);
        return;
    }
    struct wl_resource *tl = wl_resource_create(client, &xdg_toplevel_interface,
                                                wl_resource_get_version(resource), id);
    if (!tl) {
        w->active = false;
        wl_client_post_no_memory(client);
        return;
    }

    w->surface = xs->surface;
    w->xdg_surface_res = resource;
    w->xdg_toplevel_res = tl;
    w->client = client;
    xs->win_id = w->win_id;
    xs->surface->win_id = w->win_id;
    xs->surface->has_toplevel = true;
    xs->surface->initial_commit_done = false;

    wl_resource_set_implementation(tl, &g_xdg_toplevel_iface, w, xdg_toplevel_destroy_cb);
}

static void srv_xdg_surface_get_popup(struct wl_client *c, struct wl_resource *r,
                                      uint32_t id, struct wl_resource *parent,
                                      struct wl_resource *positioner) {
    struct wl_resource *popup = wl_resource_create(c, &xdg_popup_interface,
                                                   wl_resource_get_version(r), id);
    if (popup) wl_resource_set_implementation(popup, NULL, NULL, NULL);
}

static void srv_xdg_surface_set_window_geometry(struct wl_client *c, struct wl_resource *r,
                                                int32_t x, int32_t y, int32_t w, int32_t h) {}

static void srv_xdg_surface_ack_configure(struct wl_client *c, struct wl_resource *r, uint32_t serial) {
    OswXdgSurface *xs = wl_resource_get_user_data(r);
    if (!xs) return;
    OswWindow *w = osw_find_window(xs->ctx, xs->win_id);
    if (w && serial == w->last_configure_serial) {
        w->acked_configure = true;
    }
}

static const struct xdg_surface_interface g_xdg_surface_iface = {
    .destroy             = srv_xdg_surface_destroy,
    .get_toplevel        = srv_xdg_surface_get_toplevel,
    .get_popup           = srv_xdg_surface_get_popup,
    .set_window_geometry = srv_xdg_surface_set_window_geometry,
    .ack_configure       = srv_xdg_surface_ack_configure,
};

static void srv_xdg_wm_base_destroy(struct wl_client *c, struct wl_resource *r) {
    wl_resource_destroy(r);
}

static void srv_xdg_positioner_destroy(struct wl_client *c, struct wl_resource *r) {
    wl_resource_destroy(r);
}
static void srv_xdg_pos_set_size(struct wl_client *c, struct wl_resource *r, int32_t w, int32_t h) {}
static void srv_xdg_pos_set_anchor_rect(struct wl_client *c, struct wl_resource *r, int32_t x, int32_t y, int32_t w, int32_t h) {}
static void srv_xdg_pos_set_anchor(struct wl_client *c, struct wl_resource *r, uint32_t a) {}
static void srv_xdg_pos_set_gravity(struct wl_client *c, struct wl_resource *r, uint32_t g) {}
static void srv_xdg_pos_set_constraint(struct wl_client *c, struct wl_resource *r, uint32_t c_adj) {}
static void srv_xdg_pos_set_offset(struct wl_client *c, struct wl_resource *r, int32_t x, int32_t y) {}

static const struct xdg_positioner_interface g_xdg_positioner_iface = {
    .destroy                   = srv_xdg_positioner_destroy,
    .set_size                  = srv_xdg_pos_set_size,
    .set_anchor_rect           = srv_xdg_pos_set_anchor_rect,
    .set_anchor                = srv_xdg_pos_set_anchor,
    .set_gravity               = srv_xdg_pos_set_gravity,
    .set_constraint_adjustment = srv_xdg_pos_set_constraint,
    .set_offset                = srv_xdg_pos_set_offset,
};

static void srv_xdg_wm_base_create_positioner(struct wl_client *client,
                                              struct wl_resource *resource,
                                              uint32_t id) {
    struct wl_resource *pos = wl_resource_create(client, &xdg_positioner_interface,
                                                 wl_resource_get_version(resource), id);
    if (!pos) {
        wl_client_post_no_memory(client);
        return;
    }
    wl_resource_set_implementation(pos, &g_xdg_positioner_iface, NULL, NULL);
}

static void srv_xdg_wm_base_get_xdg_surface(struct wl_client *client,
                                            struct wl_resource *resource,
                                            uint32_t id,
                                            struct wl_resource *surface_res) {
    OswContext *ctx = wl_resource_get_user_data(resource);
    OswSurface *s = wl_resource_get_user_data(surface_res);
    OswXdgSurface *xs = calloc(1, sizeof(OswXdgSurface));
    if (!xs) {
        wl_client_post_no_memory(client);
        return;
    }
    xs->ctx = ctx;
    xs->surface = s;
    xs->resource = wl_resource_create(client, &xdg_surface_interface,
                                      wl_resource_get_version(resource), id);
    if (!xs->resource) {
        free(xs);
        wl_client_post_no_memory(client);
        return;
    }
    wl_resource_set_implementation(xs->resource, &g_xdg_surface_iface, xs, xdg_surface_destroy_cb);
}

static void srv_xdg_wm_base_pong(struct wl_client *c, struct wl_resource *r, uint32_t serial) {}

static const struct xdg_wm_base_interface g_xdg_wm_base_iface = {
    .destroy           = srv_xdg_wm_base_destroy,
    .create_positioner = srv_xdg_wm_base_create_positioner,
    .get_xdg_surface   = srv_xdg_wm_base_get_xdg_surface,
    .pong              = srv_xdg_wm_base_pong,
};

static void bind_xdg_wm_base(struct wl_client *client, void *data,
                             uint32_t version, uint32_t id) {
    uint32_t v = version < 2 ? version : 2;
    struct wl_resource *res = wl_resource_create(client, &xdg_wm_base_interface, (int)v, id);
    if (!res) {
        wl_client_post_no_memory(client);
        return;
    }
    wl_resource_set_implementation(res, &g_xdg_wm_base_iface, data, NULL);
}

/* =========================== wl_seat =========================== */

static void keyboard_release(struct wl_client *c, struct wl_resource *r) {
    wl_resource_destroy(r);
}

static void keyboard_destroy_cb(struct wl_resource *r) {
    OswContext *ctx = wl_resource_get_user_data(r);
    if (!ctx) return;
    for (uint32_t i = 0; i < ctx->keyboard_count; i++) {
        if (ctx->keyboards[i] == r) {
            ctx->keyboards[i] = ctx->keyboards[ctx->keyboard_count - 1];
            ctx->keyboard_count--;
            break;
        }
    }
}

static const struct wl_keyboard_interface g_keyboard_iface = {
    .release = keyboard_release,
};

static void pointer_set_cursor(struct wl_client *c, struct wl_resource *r,
                               uint32_t serial, struct wl_resource *surface,
                               int32_t hx, int32_t hy) {}
static void pointer_release(struct wl_client *c, struct wl_resource *r) {
    wl_resource_destroy(r);
}

static const struct wl_pointer_interface g_pointer_iface = {
    .set_cursor = pointer_set_cursor,
    .release    = pointer_release,
};

static void seat_get_pointer(struct wl_client *client, struct wl_resource *resource, uint32_t id) {
    struct wl_resource *res = wl_resource_create(client, &wl_pointer_interface,
                                                 wl_resource_get_version(resource), id);
    if (!res) {
        wl_client_post_no_memory(client);
        return;
    }
    wl_resource_set_implementation(res, &g_pointer_iface, NULL, NULL);
}

static void seat_get_keyboard(struct wl_client *client, struct wl_resource *resource, uint32_t id) {
    OswContext *ctx = wl_resource_get_user_data(resource);
    uint32_t v = (uint32_t)wl_resource_get_version(resource);
    struct wl_resource *res = wl_resource_create(client, &wl_keyboard_interface, (int)v, id);
    if (!res) {
        wl_client_post_no_memory(client);
        return;
    }
    wl_resource_set_implementation(res, &g_keyboard_iface, ctx, keyboard_destroy_cb);

    if (ctx && ctx->keyboard_count < OSW_MAX_KEYBOARDS) {
        ctx->keyboards[ctx->keyboard_count++] = res;
    }

    if (ctx && ctx->keymap_str && ctx->keymap_size > 0) {
        int fd = osw_create_shm_fd(ctx->keymap_size);
        if (fd >= 0) {
            void *map = mmap(NULL, ctx->keymap_size, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
            if (map != MAP_FAILED) {
                memcpy(map, ctx->keymap_str, ctx->keymap_size);
                munmap(map, ctx->keymap_size);
                wl_keyboard_send_keymap(res, WL_KEYBOARD_KEYMAP_FORMAT_XKB_V1,
                                        fd, (uint32_t)ctx->keymap_size);
            }
            close(fd);
        }
    }

    if (v >= 4) {
        /* Matches OSmund Hyprland config: repeat_rate = 40, repeat_delay = 250 */
        wl_keyboard_send_repeat_info(res, 40, 250);
    }
}

static void seat_get_touch(struct wl_client *client, struct wl_resource *resource, uint32_t id) {
    struct wl_resource *res = wl_resource_create(client, &wl_touch_interface,
                                                 wl_resource_get_version(resource), id);
    if (res) wl_resource_set_implementation(res, NULL, NULL, NULL);
}

static void seat_release(struct wl_client *client, struct wl_resource *resource) {
    wl_resource_destroy(resource);
}

static const struct wl_seat_interface g_seat_iface = {
    .get_pointer  = seat_get_pointer,
    .get_keyboard = seat_get_keyboard,
    .get_touch    = seat_get_touch,
    .release      = seat_release,
};

static void bind_seat(struct wl_client *client, void *data, uint32_t version, uint32_t id) {
    uint32_t v = version < 5 ? version : 5;
    struct wl_resource *res = wl_resource_create(client, &wl_seat_interface, (int)v, id);
    if (!res) {
        wl_client_post_no_memory(client);
        return;
    }
    wl_resource_set_implementation(res, &g_seat_iface, data, NULL);
    wl_seat_send_capabilities(res, WL_SEAT_CAPABILITY_KEYBOARD | WL_SEAT_CAPABILITY_POINTER);
    if (v >= 2) {
        wl_seat_send_name(res, "seat0");
    }
}

/* =========================== wl_output =========================== */

static void bind_output(struct wl_client *client, void *data, uint32_t version, uint32_t id) {
    OswContext *ctx = data;
    uint32_t v = version < 2 ? version : 2;
    struct wl_resource *res = wl_resource_create(client, &wl_output_interface, (int)v, id);
    if (!res) {
        wl_client_post_no_memory(client);
        return;
    }
    wl_output_send_geometry(res, 0, 0, 344, 194,
                            WL_OUTPUT_SUBPIXEL_UNKNOWN,
                            "OSmund", "osmund-wm-blood",
                            WL_OUTPUT_TRANSFORM_NORMAL);
    wl_output_send_mode(res,
                        WL_OUTPUT_MODE_CURRENT | WL_OUTPUT_MODE_PREFERRED,
                        ctx->width, ctx->height, 60000);
    if (v >= 2) {
        wl_output_send_scale(res, 1);
        wl_output_send_done(res);
    }
}

/* =========================== Nested Wayland Backend =========================== */

static void nested_wm_base_ping(void *data, struct xdg_wm_base *wm_base, uint32_t serial) {
    xdg_wm_base_pong(wm_base, serial);
}

static const struct xdg_wm_base_listener g_nested_wm_base_listener = {
    .ping = nested_wm_base_ping,
};

static void nested_xdg_surface_configure(void *data, struct xdg_surface *xs, uint32_t serial) {
    OswContext *ctx = data;
    xdg_surface_ack_configure(xs, serial);
    ctx->nested.configured = true;
}

static const struct xdg_surface_listener g_nested_xdg_surface_listener = {
    .configure = nested_xdg_surface_configure,
};

static void nested_xdg_toplevel_configure(void *data, struct xdg_toplevel *tl,
                                          int32_t w, int32_t h, struct wl_array *states) {
    OswContext *ctx = data;
    if (w > 64 && h > 64 && (w != ctx->width || h != ctx->height)) {
        ctx->width = w;
        ctx->height = h;
        OswEvent ev;
        memset(&ev, 0, sizeof(ev));
        ev.kind = OSW_EVT_OUTPUT_RESIZE;
        ev.a = w;
        ev.b = h;
        ev.time_ms = osw_monotonic_ms();
        osw_push_event(ctx, ev);
    }
}

static void nested_xdg_toplevel_close(void *data, struct xdg_toplevel *tl) {
    OswContext *ctx = data;
    ctx->nested.closed = true;
    OswEvent ev;
    memset(&ev, 0, sizeof(ev));
    ev.kind = OSW_EVT_QUIT;
    ev.time_ms = osw_monotonic_ms();
    osw_push_event(ctx, ev);
}

static const struct xdg_toplevel_listener g_nested_xdg_toplevel_listener = {
    .configure = nested_xdg_toplevel_configure,
    .close     = nested_xdg_toplevel_close,
};

static void nested_kbd_keymap(void *data, struct wl_keyboard *kbd,
                              uint32_t format, int32_t fd, uint32_t size) {
    OswContext *ctx = data;
    if (format == WL_KEYBOARD_KEYMAP_FORMAT_XKB_V1 && ctx->xkb_ctx) {
        char *map = mmap(NULL, size, PROT_READ, MAP_PRIVATE, fd, 0);
        if (map != MAP_FAILED) {
            struct xkb_keymap *km = xkb_keymap_new_from_string(
                ctx->xkb_ctx, map, XKB_KEYMAP_FORMAT_TEXT_V1, XKB_KEYMAP_COMPILE_NO_FLAGS);
            munmap(map, size);
            if (km) {
                if (ctx->nested.xkb_state) xkb_state_unref(ctx->nested.xkb_state);
                ctx->nested.xkb_state = xkb_state_new(km);
                xkb_keymap_unref(km);
            }
        }
    }
    close(fd);
}

static void nested_kbd_enter(void *data, struct wl_keyboard *kbd, uint32_t serial,
                             struct wl_surface *surface, struct wl_array *keys) {}
static void nested_kbd_leave(void *data, struct wl_keyboard *kbd, uint32_t serial,
                             struct wl_surface *surface) {}

static void nested_kbd_key(void *data, struct wl_keyboard *kbd, uint32_t serial,
                           uint32_t time, uint32_t key, uint32_t state) {
    OswContext *ctx = data;
    uint32_t sym = 0;
    if (ctx->nested.xkb_state) {
        sym = (uint32_t)xkb_state_key_get_one_sym(ctx->nested.xkb_state, key + 8);
    }
    OswEvent ev;
    memset(&ev, 0, sizeof(ev));
    ev.kind = OSW_EVT_KEY;
    ev.a = (int32_t)key;
    ev.b = (int32_t)(state == WL_KEYBOARD_KEY_STATE_PRESSED ? 1 : 0);
    ev.mods = ctx->nested.mods;
    ev.keysym = sym;
    ev.time_ms = time;
    osw_push_event(ctx, ev);
}

static void nested_kbd_modifiers(void *data, struct wl_keyboard *kbd, uint32_t serial,
                                 uint32_t depressed, uint32_t latched,
                                 uint32_t locked, uint32_t group) {
    OswContext *ctx = data;
    if (!ctx->nested.xkb_state) return;
    xkb_state_update_mask(ctx->nested.xkb_state, depressed, latched, locked, 0, 0, group);
    uint32_t m = 0;
    if (xkb_state_mod_name_is_active(ctx->nested.xkb_state, XKB_MOD_NAME_SHIFT, XKB_STATE_MODS_EFFECTIVE) > 0) m |= OSW_MOD_SHIFT;
    if (xkb_state_mod_name_is_active(ctx->nested.xkb_state, XKB_MOD_NAME_CTRL,  XKB_STATE_MODS_EFFECTIVE) > 0) m |= OSW_MOD_CTRL;
    if (xkb_state_mod_name_is_active(ctx->nested.xkb_state, XKB_MOD_NAME_ALT,   XKB_STATE_MODS_EFFECTIVE) > 0) m |= OSW_MOD_ALT;
    if (xkb_state_mod_name_is_active(ctx->nested.xkb_state, XKB_MOD_NAME_LOGO,  XKB_STATE_MODS_EFFECTIVE) > 0) m |= OSW_MOD_SUPER;
    ctx->nested.mods = m;
}

static void nested_kbd_repeat_info(void *data, struct wl_keyboard *kbd, int32_t rate, int32_t delay) {}

static const struct wl_keyboard_listener g_nested_kbd_listener = {
    .keymap      = nested_kbd_keymap,
    .enter       = nested_kbd_enter,
    .leave       = nested_kbd_leave,
    .key         = nested_kbd_key,
    .modifiers   = nested_kbd_modifiers,
    .repeat_info = nested_kbd_repeat_info,
};

static void nested_ptr_enter(void *data, struct wl_pointer *p, uint32_t serial,
                             struct wl_surface *s, wl_fixed_t sx, wl_fixed_t sy) {
    OswContext *ctx = data;
    ctx->nested.pointer_x = wl_fixed_to_int(sx);
    ctx->nested.pointer_y = wl_fixed_to_int(sy);
}
static void nested_ptr_leave(void *data, struct wl_pointer *p, uint32_t serial, struct wl_surface *s) {}
static void nested_ptr_motion(void *data, struct wl_pointer *p, uint32_t time, wl_fixed_t sx, wl_fixed_t sy) {
    OswContext *ctx = data;
    ctx->nested.pointer_x = wl_fixed_to_int(sx);
    ctx->nested.pointer_y = wl_fixed_to_int(sy);
}
static void nested_ptr_button(void *data, struct wl_pointer *p, uint32_t serial,
                              uint32_t time, uint32_t button, uint32_t state) {
    OswContext *ctx = data;
    if (state == WL_POINTER_BUTTON_STATE_PRESSED) {
        OswEvent ev;
        memset(&ev, 0, sizeof(ev));
        ev.kind = OSW_EVT_POINTER_CLICK;
        ev.a = ctx->nested.pointer_x;
        ev.b = ctx->nested.pointer_y;
        ev.mods = ctx->nested.mods;
        ev.time_ms = time;
        osw_push_event(ctx, ev);
    }
}
static void nested_ptr_axis(void *data, struct wl_pointer *p, uint32_t time, uint32_t axis, wl_fixed_t value) {}
static void nested_ptr_frame(void *data, struct wl_pointer *p) {}
static void nested_ptr_axis_source(void *data, struct wl_pointer *p, uint32_t src) {}
static void nested_ptr_axis_stop(void *data, struct wl_pointer *p, uint32_t time, uint32_t axis) {}
static void nested_ptr_axis_discrete(void *data, struct wl_pointer *p, uint32_t axis, int32_t d) {}

static const struct wl_pointer_listener g_nested_ptr_listener = {
    .enter         = nested_ptr_enter,
    .leave         = nested_ptr_leave,
    .motion        = nested_ptr_motion,
    .button        = nested_ptr_button,
    .axis          = nested_ptr_axis,
    .frame         = nested_ptr_frame,
    .axis_source   = nested_ptr_axis_source,
    .axis_stop     = nested_ptr_axis_stop,
    .axis_discrete = nested_ptr_axis_discrete,
};

static void nested_seat_capabilities(void *data, struct wl_seat *seat, uint32_t caps) {
    OswContext *ctx = data;
    if ((caps & WL_SEAT_CAPABILITY_KEYBOARD) && !ctx->nested.keyboard) {
        ctx->nested.keyboard = wl_seat_get_keyboard(seat);
        wl_keyboard_add_listener(ctx->nested.keyboard, &g_nested_kbd_listener, ctx);
    }
    if ((caps & WL_SEAT_CAPABILITY_POINTER) && !ctx->nested.pointer) {
        ctx->nested.pointer = wl_seat_get_pointer(seat);
        wl_pointer_add_listener(ctx->nested.pointer, &g_nested_ptr_listener, ctx);
    }
}
static void nested_seat_name(void *data, struct wl_seat *seat, const char *name) {}

static const struct wl_seat_listener g_nested_seat_listener = {
    .capabilities = nested_seat_capabilities,
    .name         = nested_seat_name,
};

static void nested_registry_global(void *data, struct wl_registry *reg,
                                   uint32_t name, const char *iface, uint32_t version) {
    OswContext *ctx = data;
    if (strcmp(iface, wl_compositor_interface.name) == 0) {
        ctx->nested.compositor = wl_registry_bind(reg, name, &wl_compositor_interface, version < 4 ? version : 4);
    } else if (strcmp(iface, wl_shm_interface.name) == 0) {
        ctx->nested.shm = wl_registry_bind(reg, name, &wl_shm_interface, 1);
    } else if (strcmp(iface, xdg_wm_base_interface.name) == 0) {
        ctx->nested.wm_base = wl_registry_bind(reg, name, &xdg_wm_base_interface, version < 2 ? version : 2);
        xdg_wm_base_add_listener(ctx->nested.wm_base, &g_nested_wm_base_listener, ctx);
    } else if (strcmp(iface, wl_seat_interface.name) == 0) {
        ctx->nested.seat = wl_registry_bind(reg, name, &wl_seat_interface, version < 5 ? version : 5);
        wl_seat_add_listener(ctx->nested.seat, &g_nested_seat_listener, ctx);
    }
}

static void nested_registry_remove(void *data, struct wl_registry *reg, uint32_t name) {}

static const struct wl_registry_listener g_nested_registry_listener = {
    .global        = nested_registry_global,
    .global_remove = nested_registry_remove,
};

static int nested_fd_cb(int fd, uint32_t mask, void *data) {
    (void)fd;
    OswContext *ctx = data;
    if ((mask & (WL_EVENT_HANGUP | WL_EVENT_ERROR)) ||
        wl_display_dispatch(ctx->nested.display) < 0) {
        OswEvent ev;
        memset(&ev, 0, sizeof(ev));
        ev.kind = OSW_EVT_QUIT;
        ev.time_ms = osw_monotonic_ms();
        osw_push_event(ctx, ev);
    }
    return 0;
}

static bool osw_nested_ensure_buffer(OswContext *ctx, int32_t w, int32_t h) {
    if (ctx->nested.buffer && ctx->nested.buf_w == w && ctx->nested.buf_h == h) {
        return true;
    }
    if (ctx->nested.buffer) {
        wl_buffer_destroy(ctx->nested.buffer);
        ctx->nested.buffer = NULL;
    }
    if (ctx->nested.pool) {
        wl_shm_pool_destroy(ctx->nested.pool);
        ctx->nested.pool = NULL;
    }
    if (ctx->nested.pixels && ctx->nested.pixels != MAP_FAILED) {
        munmap(ctx->nested.pixels, ctx->nested.pool_size);
        ctx->nested.pixels = NULL;
    }
    size_t sz = (size_t)w * (size_t)h * 4u;
    int fd = osw_create_shm_fd(sz);
    if (fd < 0) return false;
    uint32_t *pix = mmap(NULL, sz, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
    if (pix == MAP_FAILED) {
        close(fd);
        return false;
    }
    ctx->nested.pool = wl_shm_create_pool(ctx->nested.shm, fd, (int32_t)sz);
    close(fd);
    ctx->nested.buffer = wl_shm_pool_create_buffer(ctx->nested.pool, 0, w, h, w * 4, WL_SHM_FORMAT_XRGB8888);
    ctx->nested.pixels = pix;
    ctx->nested.pool_size = sz;
    ctx->nested.buf_w = w;
    ctx->nested.buf_h = h;
    return ctx->nested.buffer != NULL;
}

static bool osw_nested_init(OswContext *ctx) {
    ctx->nested.display = wl_display_connect(NULL);
    if (!ctx->nested.display) return false;

    ctx->nested.registry = wl_display_get_registry(ctx->nested.display);
    wl_registry_add_listener(ctx->nested.registry, &g_nested_registry_listener, ctx);
    wl_display_roundtrip(ctx->nested.display);
    wl_display_roundtrip(ctx->nested.display);

    if (!ctx->nested.compositor || !ctx->nested.shm || !ctx->nested.wm_base) {
        return false;
    }

    ctx->nested.surface = wl_compositor_create_surface(ctx->nested.compositor);
    ctx->nested.xdg_surface = xdg_wm_base_get_xdg_surface(ctx->nested.wm_base, ctx->nested.surface);
    xdg_surface_add_listener(ctx->nested.xdg_surface, &g_nested_xdg_surface_listener, ctx);
    ctx->nested.xdg_toplevel = xdg_surface_get_toplevel(ctx->nested.xdg_surface);
    xdg_toplevel_add_listener(ctx->nested.xdg_toplevel, &g_nested_xdg_toplevel_listener, ctx);
    xdg_toplevel_set_title(ctx->nested.xdg_toplevel, "OSmund Bloodlang Compositor (nested)");
    xdg_toplevel_set_app_id(ctx->nested.xdg_toplevel, "osmund-wm-blood");
    wl_surface_commit(ctx->nested.surface);
    wl_display_roundtrip(ctx->nested.display);

    int pfd = wl_display_get_fd(ctx->nested.display);
    ctx->nested.fd_source = wl_event_loop_add_fd(ctx->loop, pfd, WL_EVENT_READABLE, nested_fd_cb, ctx);
    ctx->nested.enabled = true;
    return true;
}

/* =========================== Public C ABI =========================== */

OswContext *osw_create(uint32_t backend_mode,
                       int32_t width,
                       int32_t height,
                       const uint8_t *requested_socket,
                       size_t requested_socket_len) {
    signal(SIGPIPE, SIG_IGN);
    signal(SIGINT, osw_signal_handler);
    signal(SIGTERM, osw_signal_handler);
    g_sig_quit = 0;

    OswContext *ctx = calloc(1, sizeof(OswContext));
    if (!ctx) return NULL;

    ctx->backend_mode = backend_mode;
    ctx->width = width > 0 ? width : 1920;
    ctx->height = height > 0 ? height : 1080;

    /* Create XKB GB keymap matching OSmund Hyprland input config */
    ctx->xkb_ctx = xkb_context_new(XKB_CONTEXT_NO_FLAGS);
    if (ctx->xkb_ctx) {
        struct xkb_rule_names rules;
        memset(&rules, 0, sizeof(rules));
        rules.layout = "gb";
        ctx->xkb_keymap = xkb_keymap_new_from_names(ctx->xkb_ctx, &rules, XKB_KEYMAP_COMPILE_NO_FLAGS);
        if (!ctx->xkb_keymap) {
            ctx->xkb_keymap = xkb_keymap_new_from_names(ctx->xkb_ctx, NULL, XKB_KEYMAP_COMPILE_NO_FLAGS);
        }
        if (ctx->xkb_keymap) {
            ctx->keymap_str = xkb_keymap_get_as_string(ctx->xkb_keymap, XKB_KEYMAP_FORMAT_TEXT_V1);
            if (ctx->keymap_str) {
                ctx->keymap_size = strlen(ctx->keymap_str) + 1;
            }
        }
    }

    ctx->display = wl_display_create();
    if (!ctx->display) {
        osw_destroy(ctx);
        return NULL;
    }
    ctx->loop = wl_display_get_event_loop(ctx->display);

    /* Register core Wayland globals */
    if (wl_display_init_shm(ctx->display) != 0) {
        osw_destroy(ctx);
        return NULL;
    }
    ctx->compositor_global = wl_global_create(ctx->display, &wl_compositor_interface, 4, ctx, bind_compositor);
    ctx->subcompositor_global = wl_global_create(ctx->display, &wl_subcompositor_interface, 1, ctx, bind_subcompositor);
    ctx->data_device_mgr_global = wl_global_create(ctx->display, &wl_data_device_manager_interface, 3, ctx, bind_data_device_manager);
    ctx->xdg_wm_base_global = wl_global_create(ctx->display, &xdg_wm_base_interface, 2, ctx, bind_xdg_wm_base);
    ctx->seat_global = wl_global_create(ctx->display, &wl_seat_interface, 5, ctx, bind_seat);
    ctx->output_global = wl_global_create(ctx->display, &wl_output_interface, 2, ctx, bind_output);

    if (requested_socket && requested_socket_len > 0 && requested_socket_len < sizeof(ctx->socket_name)) {
        memcpy(ctx->socket_name, requested_socket, requested_socket_len);
        ctx->socket_name[requested_socket_len] = '\0';
        if (wl_display_add_socket(ctx->display, ctx->socket_name) != 0) {
            osw_destroy(ctx);
            return NULL;
        }
    } else {
        const char *sock = wl_display_add_socket_auto(ctx->display);
        if (!sock) {
            osw_destroy(ctx);
            return NULL;
        }
        strncpy(ctx->socket_name, sock, sizeof(ctx->socket_name) - 1);
    }

    if (backend_mode == OSW_BACKEND_NESTED) {
        if (!osw_nested_init(ctx)) {
            osw_destroy(ctx);
            return NULL;
        }
    }

    return ctx;
}

void osw_destroy(OswContext *ctx) {
    if (!ctx) return;

    if (ctx->nested.fd_source) wl_event_source_remove(ctx->nested.fd_source);
    if (ctx->nested.buffer) wl_buffer_destroy(ctx->nested.buffer);
    if (ctx->nested.pool) wl_shm_pool_destroy(ctx->nested.pool);
    if (ctx->nested.pixels && ctx->nested.pixels != MAP_FAILED) munmap(ctx->nested.pixels, ctx->nested.pool_size);
    if (ctx->nested.xdg_toplevel) xdg_toplevel_destroy(ctx->nested.xdg_toplevel);
    if (ctx->nested.xdg_surface) xdg_surface_destroy(ctx->nested.xdg_surface);
    if (ctx->nested.surface) wl_surface_destroy(ctx->nested.surface);
    if (ctx->nested.keyboard) wl_keyboard_destroy(ctx->nested.keyboard);
    if (ctx->nested.pointer) wl_pointer_destroy(ctx->nested.pointer);
    if (ctx->nested.seat) wl_seat_destroy(ctx->nested.seat);
    if (ctx->nested.wm_base) xdg_wm_base_destroy(ctx->nested.wm_base);
    if (ctx->nested.shm) wl_shm_destroy(ctx->nested.shm);
    if (ctx->nested.compositor) wl_compositor_destroy(ctx->nested.compositor);
    if (ctx->nested.registry) wl_registry_destroy(ctx->nested.registry);
    if (ctx->nested.display) wl_display_disconnect(ctx->nested.display);
    if (ctx->nested.xkb_state) xkb_state_unref(ctx->nested.xkb_state);

    if (ctx->display) {
        wl_display_destroy_clients(ctx->display);
        wl_display_destroy(ctx->display);
    }

    if (ctx->keymap_str) free(ctx->keymap_str);
    if (ctx->xkb_keymap) xkb_keymap_unref(ctx->xkb_keymap);
    if (ctx->xkb_ctx) xkb_context_unref(ctx->xkb_ctx);
    free(ctx);
}

size_t osw_socket_name(const OswContext *ctx, uint8_t *out, size_t out_len) {
    if (!ctx) return 0;
    size_t len = strlen(ctx->socket_name);
    size_t copy = len < out_len ? len : out_len;
    if (out && copy > 0) memcpy(out, ctx->socket_name, copy);
    return copy;
}

int32_t osw_dispatch(OswContext *ctx, int32_t timeout_ms) {
    if (!ctx || !ctx->loop) return -1;
    if (g_sig_quit) {
        OswEvent ev;
        memset(&ev, 0, sizeof(ev));
        ev.kind = OSW_EVT_QUIT;
        ev.time_ms = osw_monotonic_ms();
        osw_push_event(ctx, ev);
        g_sig_quit = 0;
        return 0;
    }
    wl_display_flush_clients(ctx->display);
    if (ctx->nested.enabled && ctx->nested.display) {
        wl_display_flush(ctx->nested.display);
    }
    int rc = wl_event_loop_dispatch(ctx->loop, timeout_ms);
    if (rc < 0 && errno == EINTR && g_sig_quit) {
        OswEvent ev;
        memset(&ev, 0, sizeof(ev));
        ev.kind = OSW_EVT_QUIT;
        ev.time_ms = osw_monotonic_ms();
        osw_push_event(ctx, ev);
        g_sig_quit = 0;
        return 0;
    }
    wl_display_flush_clients(ctx->display);
    return rc;
}

int32_t osw_poll_event(OswContext *ctx, OswEvent *out_evt) {
    if (!ctx || !out_evt || ctx->q_count == 0) return 0;
    *out_evt = ctx->queue[ctx->q_head];
    ctx->q_head = (ctx->q_head + 1) % OSW_EVENT_QUEUE_CAP;
    ctx->q_count--;
    return 1;
}

void osw_flush_clients(OswContext *ctx) {
    if (ctx && ctx->display) {
        wl_display_flush_clients(ctx->display);
    }
}

void osw_configure_toplevel(OswContext *ctx,
                            uint32_t win_id,
                            int32_t width,
                            int32_t height,
                            uint32_t activated) {
    OswWindow *w = osw_find_window(ctx, win_id);
    if (!w || !w->xdg_toplevel_res || !w->xdg_surface_res) return;

    struct wl_array states;
    wl_array_init(&states);
    if (activated) {
        uint32_t *s = wl_array_add(&states, sizeof(uint32_t));
        if (s) *s = XDG_TOPLEVEL_STATE_ACTIVATED;
    }
    if (wl_resource_get_version(w->xdg_toplevel_res) >= 2) {
        uint32_t tiled[4] = {
            XDG_TOPLEVEL_STATE_TILED_LEFT,
            XDG_TOPLEVEL_STATE_TILED_RIGHT,
            XDG_TOPLEVEL_STATE_TILED_TOP,
            XDG_TOPLEVEL_STATE_TILED_BOTTOM,
        };
        for (int i = 0; i < 4; i++) {
            uint32_t *s = wl_array_add(&states, sizeof(uint32_t));
            if (s) *s = tiled[i];
        }
    }

    xdg_toplevel_send_configure(w->xdg_toplevel_res, width, height, &states);
    wl_array_release(&states);

    uint32_t serial = wl_display_next_serial(ctx->display);
    w->last_configure_serial = serial;
    xdg_surface_send_configure(w->xdg_surface_res, serial);
    wl_display_flush_clients(ctx->display);
}

void osw_close_toplevel(OswContext *ctx, uint32_t win_id) {
    OswWindow *w = osw_find_window(ctx, win_id);
    if (!w || !w->xdg_toplevel_res) return;
    xdg_toplevel_send_close(w->xdg_toplevel_res);
    wl_display_flush_clients(ctx->display);
}

void osw_set_keyboard_focus(OswContext *ctx, uint32_t win_id) {
    if (!ctx) return;
    if (ctx->focused_win_id == win_id) return;

    uint32_t serial = wl_display_next_serial(ctx->display);

    OswWindow *prev = osw_find_window(ctx, ctx->focused_win_id);
    if (prev && prev->surface && prev->surface->resource) {
        for (uint32_t i = 0; i < ctx->keyboard_count; i++) {
            if (wl_resource_get_client(ctx->keyboards[i]) == prev->client) {
                wl_keyboard_send_leave(ctx->keyboards[i], serial, prev->surface->resource);
            }
        }
    }

    ctx->focused_win_id = win_id;

    OswWindow *next = osw_find_window(ctx, win_id);
    if (next && next->surface && next->surface->resource) {
        struct wl_array keys;
        wl_array_init(&keys);
        for (uint32_t i = 0; i < ctx->keyboard_count; i++) {
            if (wl_resource_get_client(ctx->keyboards[i]) == next->client) {
                wl_keyboard_send_enter(ctx->keyboards[i], serial, next->surface->resource, &keys);
            }
        }
        wl_array_release(&keys);
    }
    wl_display_flush_clients(ctx->display);
}

void osw_forward_key(OswContext *ctx,
                     uint32_t win_id,
                     uint32_t keycode,
                     uint32_t pressed,
                     uint32_t mods,
                     uint64_t time_ms) {
    OswWindow *w = osw_find_window(ctx, win_id);
    if (!w) return;
    uint32_t serial = wl_display_next_serial(ctx->display);
    for (uint32_t i = 0; i < ctx->keyboard_count; i++) {
        if (wl_resource_get_client(ctx->keyboards[i]) == w->client) {
            wl_keyboard_send_modifiers(ctx->keyboards[i], serial, mods, 0, 0, 0);
            wl_keyboard_send_key(ctx->keyboards[i], serial, (uint32_t)time_ms, keycode,
                                 pressed ? WL_KEYBOARD_KEY_STATE_PRESSED : WL_KEYBOARD_KEY_STATE_RELEASED);
        }
    }
    wl_display_flush_clients(ctx->display);
}

int32_t osw_blit_surface(OswContext *ctx,
                         uint32_t win_id,
                         uint32_t *fb,
                         size_t fb_len,
                         int32_t fb_w,
                         int32_t fb_h,
                         int32_t dst_x,
                         int32_t dst_y,
                         int32_t dst_w,
                         int32_t dst_h) {
    OswWindow *w = osw_find_window(ctx, win_id);
    if (!w || !w->surface || !w->surface->current_buffer || !fb) return 0;

    struct wl_shm_buffer *shm = wl_shm_buffer_get(w->surface->current_buffer);
    if (!shm) return 0;

    int32_t sw = wl_shm_buffer_get_width(shm);
    int32_t sh = wl_shm_buffer_get_height(shm);
    int32_t stride = wl_shm_buffer_get_stride(shm);
    uint32_t fmt = wl_shm_buffer_get_format(shm);
    if (fmt != WL_SHM_FORMAT_ARGB8888 && fmt != WL_SHM_FORMAT_XRGB8888) return 0;

    int32_t copy_w = sw < dst_w ? sw : dst_w;
    int32_t copy_h = sh < dst_h ? sh : dst_h;
    if (dst_x < 0 || dst_y < 0 || copy_w <= 0 || copy_h <= 0) return 0;
    if (dst_x + copy_w > fb_w) copy_w = fb_w - dst_x;
    if (dst_y + copy_h > fb_h) copy_h = fb_h - dst_y;
    if (copy_w <= 0 || copy_h <= 0) return 0;
    if ((size_t)(dst_y + copy_h) * (size_t)fb_w > fb_len) return 0;

    wl_shm_buffer_begin_access(shm);
    const uint8_t *src_bytes = wl_shm_buffer_get_data(shm);
    for (int32_t row = 0; row < copy_h; row++) {
        const uint32_t *src_row = (const uint32_t *)(src_bytes + (size_t)row * (size_t)stride);
        uint32_t *dst_row = fb + (size_t)(dst_y + row) * (size_t)fb_w + (size_t)dst_x;
        memcpy(dst_row, src_row, (size_t)copy_w * sizeof(uint32_t));
    }
    wl_shm_buffer_end_access(shm);
    return 1;
}

int32_t osw_present(OswContext *ctx,
                    const uint32_t *fb,
                    size_t fb_len,
                    int32_t fb_w,
                    int32_t fb_h,
                    uint32_t time_ms) {
    if (!ctx) return -1;

    /* Nested backend: push Blood-composited framebuffer to parent Wayland compositor */
    if (ctx->nested.enabled && ctx->nested.configured && fb && fb_w > 0 && fb_h > 0) {
        size_t needed = (size_t)fb_w * (size_t)fb_h;
        if (needed <= fb_len && osw_nested_ensure_buffer(ctx, fb_w, fb_h)) {
            memcpy(ctx->nested.pixels, fb, needed * sizeof(uint32_t));
            wl_surface_attach(ctx->nested.surface, ctx->nested.buffer, 0, 0);
            wl_surface_damage_buffer(ctx->nested.surface, 0, 0, fb_w, fb_h);
            wl_surface_commit(ctx->nested.surface);
            wl_display_flush(ctx->nested.display);
        }
    }

    /* Fire wl_surface.frame callbacks for all active client surfaces */
    for (uint32_t i = 0; i < OSW_MAX_WINDOWS; i++) {
        if (!ctx->windows[i].active || !ctx->windows[i].surface) continue;
        OswSurface *s = ctx->windows[i].surface;
        for (uint32_t j = 0; j < s->active_frame_cb_count; j++) {
            wl_callback_send_done(s->active_frame_cbs[j], time_ms);
            wl_resource_destroy(s->active_frame_cbs[j]);
        }
        s->active_frame_cb_count = 0;
    }
    wl_display_flush_clients(ctx->display);
    return 0;
}

uint32_t osw_client_count(const OswContext *ctx) {
    if (!ctx) return 0;
    uint32_t n = 0;
    for (uint32_t i = 0; i < OSW_MAX_WINDOWS; i++) {
        if (ctx->windows[i].active) n++;
    }
    return n;
}
