#ifndef OSMUND_WL_BRIDGE_H
#define OSMUND_WL_BRIDGE_H

#include <stddef.h>
#include <stdint.h>

typedef struct OswContext OswContext;

/* Event kinds pushed from Wayland server/nested-client into Bloodlang */
enum {
    OSW_EVT_NONE             = 0,
    OSW_EVT_TOPLEVEL_NEW     = 1,
    OSW_EVT_TOPLEVEL_COMMIT  = 2,
    OSW_EVT_TOPLEVEL_DESTROY = 3,
    OSW_EVT_KEY              = 4,
    OSW_EVT_POINTER_CLICK    = 5,
    OSW_EVT_OUTPUT_RESIZE    = 6,
    OSW_EVT_QUIT             = 7
};

/* Modifier flags matching Bloodlang keybind dispatcher */
enum {
    OSW_MOD_SHIFT = 1u << 0,
    OSW_MOD_CTRL  = 1u << 1,
    OSW_MOD_ALT   = 1u << 2,
    OSW_MOD_SUPER = 1u << 3
};

/* Backend modes */
enum {
    OSW_BACKEND_HEADLESS = 0,
    OSW_BACKEND_NESTED   = 1
};

/* Flat C ABI event passed by pointer into Bloodlang */
typedef struct OswEvent {
    uint32_t kind;
    uint32_t win_id;
    int32_t  a;
    int32_t  b;
    uint32_t mods;
    uint32_t keysym;
    uint64_t time_ms;
} OswEvent;

/* Lifecycle */
OswContext *osw_create(uint32_t backend_mode,
                       int32_t width,
                       int32_t height,
                       const uint8_t *requested_socket,
                       size_t requested_socket_len);
void osw_destroy(OswContext *ctx);

/* Query active WAYLAND_DISPLAY socket name */
size_t osw_socket_name(const OswContext *ctx, uint8_t *out, size_t out_len);

/* Event loop & queue */
int32_t osw_dispatch(OswContext *ctx, int32_t timeout_ms);
int32_t osw_poll_event(OswContext *ctx, OswEvent *out_evt);
void    osw_flush_clients(OswContext *ctx);

/* Toplevel management */
void osw_configure_toplevel(OswContext *ctx,
                            uint32_t win_id,
                            int32_t width,
                            int32_t height,
                            uint32_t activated);
void osw_close_toplevel(OswContext *ctx, uint32_t win_id);
void osw_set_keyboard_focus(OswContext *ctx, uint32_t win_id);
void osw_forward_key(OswContext *ctx,
                     uint32_t win_id,
                     uint32_t keycode,
                     uint32_t pressed,
                     uint32_t mods,
                     uint64_t time_ms);

/* Surface pixel blitting into Blood-owned ARGB8888 framebuffer */
int32_t osw_blit_surface(OswContext *ctx,
                         uint32_t win_id,
                         uint32_t *fb,
                         size_t fb_len,
                         int32_t fb_w,
                         int32_t fb_h,
                         int32_t dst_x,
                         int32_t dst_y,
                         int32_t dst_w,
                         int32_t dst_h);

/* Present framebuffer (nested: commit to parent Wayland; headless: no-op) + fire frame callbacks */
int32_t osw_present(OswContext *ctx,
                    const uint32_t *fb,
                    size_t fb_len,
                    int32_t fb_w,
                    int32_t fb_h,
                    uint32_t time_ms);

/* Query live connected client count & surface buffer dimensions */
uint32_t osw_client_count(const OswContext *ctx);
uint64_t osw_monotonic_ms(void);

#endif /* OSMUND_WL_BRIDGE_H */
