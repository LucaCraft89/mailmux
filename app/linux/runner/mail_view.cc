#include "mail_view.h"

#include <dlfcn.h>
#include <gtk/gtk.h>
#include <webkit2/webkit2.h>

#include <algorithm>
#include <cmath>
#include <cstring>

// Flutter has no web view on Linux. A message needs none of what makes a
// web view hard: it runs no scripts, loads nothing and does not change. So
// it is drawn once into a picture, off screen.
//
// WebKitGTK is not linked but looked for when the first message is opened:
// the system keeps it up to date, and without it the app still runs and
// shows the text of messages.

namespace {

// The checked cast of the headers would need the library when linking.
#define AS_WEB_VIEW(p) reinterpret_cast<WebKitWebView*>(p)

// Pictures are cut into strips of this height; graphics cards have limits.
constexpr int kStrip = 2048;
// The most that cairo can draw.
constexpr int kMaxHeight = 32000;
constexpr int kTimeoutSeconds = 15;

#define WEBKIT_FUNCTIONS(F)                    \
  F(webkit_web_context_new_ephemeral)          \
  F(webkit_web_view_new_with_context)          \
  F(webkit_web_view_get_settings)              \
  F(webkit_web_view_load_html)                 \
  F(webkit_web_view_stop_loading)              \
  F(webkit_web_view_set_zoom_level)            \
  F(webkit_web_view_evaluate_javascript)       \
  F(webkit_web_view_evaluate_javascript_finish) \
  F(webkit_web_view_get_snapshot)              \
  F(webkit_web_view_get_snapshot_finish)       \
  F(webkit_policy_decision_ignore)             \
  F(jsc_value_to_string)

struct WebKit {
#define F(name) decltype(&::name) name;
  WEBKIT_FUNCTIONS(F)
#undef F
};

// Null when the system has no WebKitGTK that is new enough.
const WebKit* webkit() {
  static WebKit lib;
  static const WebKit* loaded = []() -> const WebKit* {
    void* so = nullptr;
    for (const char* name :
         {"libwebkit2gtk-4.1.so.0", "libwebkit2gtk-4.0.so.37"}) {
      if ((so = dlopen(name, RTLD_NOW | RTLD_GLOBAL)) != nullptr) break;
    }
    if (so == nullptr) return nullptr;
#define F(name)                                                          \
  lib.name = reinterpret_cast<decltype(lib.name)>(dlsym(so, #name));     \
  if (lib.name == nullptr) {                                             \
    g_warning("WebKitGTK is too old: no %s", #name);                     \
    return nullptr;                                                      \
  }
    WEBKIT_FUNCTIONS(F)
#undef F
    return &lib;
  }();
  return loaded;
}

// The app asks for one message at a time and waits for the answer.
struct Job {
  FlMethodCall* call = nullptr;
  GtkWidget* window = nullptr;
  WebKitWebView* view = nullptr;
  int width = 0;
  double scale = 1;
  bool started = false;
  guint timeout = 0;
  gchar* links = nullptr;
  double height = 0;
};
Job* job = nullptr;

// Runs in the page after it was laid out. The message's own scripts never
// do.
const char kMeasure[] = R"js((() => {
  // What is wider than the view shrinks, down to a third.
  const root = document.documentElement;
  let zoom = 1;
  if (root.scrollWidth > root.clientWidth) root.classList.remove('fit');
  for (let i = 0; i < 4 && root.scrollWidth > root.clientWidth && zoom > 0.34; i++) {
    zoom = Math.max(0.34, zoom * root.clientWidth / (root.scrollWidth + 1));
    document.body.style.zoom = zoom;
  }
  const h = Math.ceil(root.getBoundingClientRect().height);
  const links = [];
  for (const a of document.querySelectorAll('a[href]')) {
    const u = a.href;
    if (!/^(https?|mailto):/i.test(u)) continue;
    const parts = [...a.getClientRects()];
    for (const i of a.querySelectorAll('img')) parts.push(i.getBoundingClientRect());
    for (const r of parts) {
      if (r.width < 1 || r.height < 1) continue;
      links.push([r.x + scrollX, r.y + scrollY, r.width, r.height, u]);
      if (links.length > 4000) break;
    }
  }
  const marks = [];
  for (const e of document.querySelectorAll('mark[data-f]')) {
    const r = e.getBoundingClientRect();
    marks.push([parseInt(e.dataset.f) || 0, r.x + scrollX, r.y + scrollY, r.width, r.height]);
  }
  return JSON.stringify({height: h, links, marks});
})())js";

void end_job(FlMethodResponse* response) {
  Job* j = job;
  job = nullptr;
  if (j->timeout != 0) g_source_remove(j->timeout);
  g_autoptr(FlMethodResponse) owned = response;
  g_autoptr(GError) error = nullptr;
  if (!fl_method_call_respond(j->call, owned, &error)) {
    g_warning("no answer about a message: %s", error->message);
  }
  g_object_unref(j->call);
  if (j->view != nullptr) {
    g_signal_handlers_disconnect_by_data(j->view, j);
    webkit()->webkit_web_view_stop_loading(j->view);
  }
  // Destroyed later: this may run inside one of the view's signals.
  if (j->window != nullptr) {
    g_idle_add(
        [](gpointer w) -> gboolean {
          gtk_widget_destroy(GTK_WIDGET(w));
          return G_SOURCE_REMOVE;
        },
        j->window);
  }
  g_free(j->links);
  delete j;
}

void fail(const char* code, const char* message) {
  end_job(FL_METHOD_RESPONSE(
      fl_method_error_response_new(code, message, nullptr)));
}

void on_snapshot(GObject* source, GAsyncResult* result, gpointer data) {
  g_autoptr(GError) error = nullptr;
  cairo_surface_t* picture =
      webkit()->webkit_web_view_get_snapshot_finish(
          AS_WEB_VIEW(source), result, &error);
  if (job != data) {  // Too late.
    if (picture != nullptr) cairo_surface_destroy(picture);
    return;
  }
  if (picture == nullptr) return fail("draw", error->message);

  const int w = job->width;
  const int h = static_cast<int>(std::ceil(job->height * job->scale));
  g_autoptr(FlValue) strips = fl_value_new_list();
  for (int top = 0; top < h; top += kStrip) {
    const int rows = std::min(kStrip, h - top);
    // Drawn over white into a known format, whatever WebKit returns.
    cairo_surface_t* strip =
        cairo_image_surface_create(CAIRO_FORMAT_ARGB32, w, rows);
    cairo_t* cr = cairo_create(strip);
    cairo_set_source_rgb(cr, 1, 1, 1);
    cairo_paint(cr);
    cairo_set_source_surface(cr, picture, 0, -top);
    cairo_paint(cr);
    cairo_destroy(cr);
    cairo_surface_flush(strip);
    // The rows of this format have no padding: a pixel is four bytes.
    fl_value_append_take(
        strips, fl_value_new_uint8_list(cairo_image_surface_get_data(strip),
                                        static_cast<size_t>(w) * 4 * rows));
    cairo_surface_destroy(strip);
  }
  cairo_surface_destroy(picture);

  g_autoptr(FlValue) out = fl_value_new_map();
  fl_value_set_string_take(out, "width", fl_value_new_int(w));
  fl_value_set_string_take(out, "height", fl_value_new_int(h));
  fl_value_set_string_take(out, "strip", fl_value_new_int(kStrip));
  fl_value_set_string_take(out, "scale", fl_value_new_float(job->scale));
  fl_value_set_string_take(out, "links", fl_value_new_string(job->links));
  fl_value_set_string(out, "strips", strips);
  end_job(FL_METHOD_RESPONSE(fl_method_success_response_new(out)));
}

void on_measured(GObject* source, GAsyncResult* result, gpointer data) {
  g_autoptr(GError) error = nullptr;
  JSCValue* value =
      webkit()->webkit_web_view_evaluate_javascript_finish(
          AS_WEB_VIEW(source), result, &error);
  if (job != data) {
    if (value != nullptr) g_object_unref(value);
    return;
  }
  if (value == nullptr) return fail("measure", error->message);
  job->links = webkit()->jsc_value_to_string(value);
  g_object_unref(value);
  // {"height":123.4,...
  const char* colon = strchr(job->links, ':');
  job->height = colon == nullptr ? 0 : g_ascii_strtod(colon + 1, nullptr);
  if (job->height < 1) return fail("measure", "no height");
  if (job->height * job->scale > kMaxHeight) {
    return fail("too_long", "taller than can be drawn");
  }
  webkit()->webkit_web_view_get_snapshot(
      AS_WEB_VIEW(source), WEBKIT_SNAPSHOT_REGION_FULL_DOCUMENT,
      WEBKIT_SNAPSHOT_OPTIONS_NONE, nullptr, on_snapshot, job);
}

void on_load(WebKitWebView* view, WebKitLoadEvent event, gpointer data) {
  if (job != data || event != WEBKIT_LOAD_FINISHED) return;
  webkit()->webkit_web_view_evaluate_javascript(
      view, kMeasure, -1, "mailmux", nullptr, nullptr, on_measured, job);
}

// The message itself may load, once; nothing else may.
gboolean on_decide(WebKitWebView*, WebKitPolicyDecision* decision,
                   WebKitPolicyDecisionType type, gpointer data) {
  if (job == data && !job->started &&
      type == WEBKIT_POLICY_DECISION_TYPE_NAVIGATION_ACTION) {
    job->started = true;
    return FALSE;
  }
  if (type == WEBKIT_POLICY_DECISION_TYPE_RESPONSE) return FALSE;
  webkit()->webkit_policy_decision_ignore(decision);
  return TRUE;
}

void on_crash(WebKitWebView*, WebKitWebProcessTerminationReason,
              gpointer data) {
  if (job == data) fail("crashed", "the web process ended");
}

void render(FlMethodCall* call) {
  const WebKit* wk = webkit();
  FlValue* args = fl_method_call_get_args(call);
  FlValue* html = fl_value_lookup_string(args, "html");
  FlValue* width = fl_value_lookup_string(args, "width");
  FlValue* scale = fl_value_lookup_string(args, "scale");

  job = new Job();
  job->call = FL_METHOD_CALL(g_object_ref(call));
  if (wk == nullptr) return fail("no_webkit", "WebKitGTK 4.1 not found");
  if (html == nullptr || width == nullptr || scale == nullptr) {
    return fail("arguments", "html, width and scale are needed");
  }
  job->scale = fl_value_get_float(scale);
  job->width = std::max(
      1, static_cast<int>(std::ceil(fl_value_get_float(width) * job->scale)));

  // Nothing is kept on disk, and messages share nothing.
  WebKitWebContext* context = wk->webkit_web_context_new_ephemeral();
  GtkWidget* widget = wk->webkit_web_view_new_with_context(context);
  g_object_unref(context);
  job->view = reinterpret_cast<WebKitWebView*>(widget);
  g_object_set(wk->webkit_web_view_get_settings(job->view),
               // Only for measuring: markup has none (below).
               "enable-javascript", TRUE, "enable-javascript-markup", FALSE,
               "javascript-can-open-windows-automatically", FALSE,
               "hardware-acceleration-policy",
               WEBKIT_HARDWARE_ACCELERATION_POLICY_NEVER, "enable-media",
               FALSE, "enable-webgl", FALSE, "enable-webaudio", FALSE,
               "enable-html5-database", FALSE, "enable-html5-local-storage",
               FALSE, "allow-file-access-from-file-urls", FALSE, nullptr);
  wk->webkit_web_view_set_zoom_level(job->view, job->scale);
  g_signal_connect(widget, "load-changed", G_CALLBACK(on_load), job);
  g_signal_connect(widget, "decide-policy", G_CALLBACK(on_decide), job);
  g_signal_connect(widget, "web-process-terminated", G_CALLBACK(on_crash),
                   job);

  job->window = gtk_offscreen_window_new();
  gtk_window_set_default_size(GTK_WINDOW(job->window), job->width, 400);
  gtk_widget_set_size_request(widget, job->width, 400);
  gtk_container_add(GTK_CONTAINER(job->window), widget);
  gtk_widget_show_all(job->window);
  job->timeout = g_timeout_add_seconds(
      kTimeoutSeconds,
      [](gpointer data) -> gboolean {
        if (job == data) {
          job->timeout = 0;
          fail("timeout", "drawing took too long");
        }
        return G_SOURCE_REMOVE;
      },
      job);
  wk->webkit_web_view_load_html(job->view, fl_value_get_string(html),
                                "about:blank");
}

void on_call(FlMethodChannel*, FlMethodCall* call, gpointer) {
  const gchar* name = fl_method_call_get_name(call);
  if (strcmp(name, "available") == 0) {
    g_autoptr(FlValue) yes = fl_value_new_bool(webkit() != nullptr);
    fl_method_call_respond_success(call, yes, nullptr);
  } else if (strcmp(name, "render") != 0) {
    fl_method_call_respond_not_implemented(call, nullptr);
  } else if (job != nullptr) {
    fl_method_call_respond_error(call, "busy", "one at a time", nullptr,
                                 nullptr);
  } else {
    render(call);
  }
}

}  // namespace

void mail_view_register(FlBinaryMessenger* messenger) {
  g_autoptr(FlStandardMethodCodec) codec = fl_standard_method_codec_new();
  // Lives as long as the app.
  static FlMethodChannel* channel = fl_method_channel_new(
      messenger, "mailmux/mail_view", FL_METHOD_CODEC(codec));
  fl_method_channel_set_method_call_handler(channel, on_call, nullptr,
                                            nullptr);
}
