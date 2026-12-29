#include "my_application.h"

#include <flutter_linux/flutter_linux.h>

#include <cstring>

#include "flutter/generated_plugin_registrant.h"
#include "mail_view.h"
#include "secrets.h"

struct _MyApplication {
  GtkApplication parent_instance;
  char** dart_entrypoint_arguments;
  GtkWindow* window;
  FlMethodChannel* channel;
  FlMethodChannel* device_color;
  FlMethodChannel* outside;
  // A mailto link that the app has not taken yet.
  gchar* mailto;
  // Started without a window, which shows when it is asked for.
  gboolean background;
  // Closing the window hides it.
  gboolean keep_running;
};

G_DEFINE_TYPE(MyApplication, my_application, GTK_TYPE_APPLICATION)

// Called when first Flutter frame received.
static void first_frame_cb(MyApplication* self, FlView* view) {
  if (!self->background) {
    gtk_widget_show(gtk_widget_get_toplevel(GTK_WIDGET(view)));
  }
}

static void show_window(MyApplication* self) {
  self->background = FALSE;
  gtk_widget_show(GTK_WIDGET(self->window));
  gtk_window_present(self->window);
}

static gboolean delete_event_cb(GtkWidget* window, GdkEvent*, gpointer data) {
  if (!MY_APPLICATION(data)->keep_running) return FALSE;
  gtk_widget_hide(window);
  return TRUE;
}

// The channel "mailmux/window": keepRunning {on}, show, quit.
static void window_call_cb(FlMethodChannel*, FlMethodCall* call,
                           gpointer data) {
  MyApplication* self = MY_APPLICATION(data);
  const gchar* name = fl_method_call_get_name(call);
  if (strcmp(name, "keepRunning") == 0) {
    FlValue* on = fl_value_lookup_string(fl_method_call_get_args(call), "on");
    self->keep_running = on != nullptr && fl_value_get_bool(on);
  } else if (strcmp(name, "show") == 0) {
    show_window(self);
  } else if (strcmp(name, "quit") == 0) {
    g_action_group_activate_action(G_ACTION_GROUP(self), "quit", nullptr);
  } else {
    fl_method_call_respond_not_implemented(call, nullptr);
    return;
  }
  fl_method_call_respond_success(call, nullptr, nullptr);
}

// The accent colour the user chose for the desktop, or its theme's. -1: none.
static gint64 accent_color(GtkWidget* window) {
  double rgb[3] = {-1, -1, -1};
  g_autoptr(GDBusConnection) bus =
      g_bus_get_sync(G_BUS_TYPE_SESSION, nullptr, nullptr);
  if (bus != nullptr) {
    g_autoptr(GVariant) reply = g_dbus_connection_call_sync(
        bus, "org.freedesktop.portal.Desktop",
        "/org/freedesktop/portal/desktop", "org.freedesktop.portal.Settings",
        "Read",
        g_variant_new("(ss)", "org.freedesktop.appearance", "accent-color"),
        G_VARIANT_TYPE("(v)"), G_DBUS_CALL_FLAGS_NO_AUTO_START, 500, nullptr,
        nullptr);
    if (reply != nullptr) {
      g_autoptr(GVariant) value = nullptr;
      g_variant_get(reply, "(v)", &value);
      // Older portals wrap it once more.
      while (g_variant_is_of_type(value, G_VARIANT_TYPE_VARIANT)) {
        GVariant* inner = g_variant_get_variant(value);
        g_variant_unref(value);
        value = inner;
      }
      if (g_variant_is_of_type(value, G_VARIANT_TYPE("(ddd)"))) {
        g_variant_get(value, "(ddd)", &rgb[0], &rgb[1], &rgb[2]);
      }
    }
  }
  // Out of range: none is set.
  bool ok = true;
  for (double c : rgb) ok = ok && c >= 0 && c <= 1;
  if (!ok) {
    GdkRGBA c;
    if (!gtk_style_context_lookup_color(gtk_widget_get_style_context(window),
                                        "theme_selected_bg_color", &c)) {
      return -1;
    }
    rgb[0] = c.red;
    rgb[1] = c.green;
    rgb[2] = c.blue;
  }
  gint64 out = 0;
  for (double c : rgb) out = out << 8 | static_cast<gint64>(c * 255 + 0.5);
  return out;
}

// The channel "mailmux/device_color": get.
static void device_color_call_cb(FlMethodChannel*, FlMethodCall* call,
                                 gpointer data) {
  const gint64 color = accent_color(GTK_WIDGET(MY_APPLICATION(data)->window));
  g_autoptr(FlValue) value =
      color < 0 ? fl_value_new_null() : fl_value_new_int(color);
  fl_method_call_respond_success(call, value, nullptr);
}

// The channel "mailmux/outside": take. "changed" goes the other way.
static void outside_call_cb(FlMethodChannel*, FlMethodCall* call,
                            gpointer data) {
  MyApplication* self = MY_APPLICATION(data);
  if (strcmp(fl_method_call_get_name(call), "take") != 0) {
    fl_method_call_respond_not_implemented(call, nullptr);
    return;
  }
  g_autoptr(FlValue) value = nullptr;
  if (self->mailto == nullptr) {
    value = fl_value_new_null();
  } else {
    value = fl_value_new_map();
    fl_value_set_string_take(value, "mailto",
                             fl_value_new_string(self->mailto));
    g_clear_pointer(&self->mailto, g_free);
  }
  fl_method_call_respond_success(call, value, nullptr);
}

// The action "mailto", also from a second start.
static void mailto_cb(GSimpleAction*, GVariant* link, gpointer data) {
  MyApplication* self = MY_APPLICATION(data);
  g_free(self->mailto);
  self->mailto = g_variant_dup_string(link, nullptr);
  if (self->outside != nullptr) {
    fl_method_channel_invoke_method(self->outside, "changed", nullptr, nullptr,
                                    nullptr, nullptr);
  }
}

// Implements GApplication::activate.
static void my_application_activate(GApplication* application) {
  MyApplication* self = MY_APPLICATION(application);

  // Started a second time: the first one answers.
  if (self->window != nullptr) {
    show_window(self);
    return;
  }

  GtkWindow* window =
      GTK_WINDOW(gtk_application_window_new(GTK_APPLICATION(application)));
  self->window = window;
  g_signal_connect(window, "delete-event", G_CALLBACK(delete_event_cb), self);
  gtk_window_set_default_size(window, 1280, 720);

  gtk_window_set_title(window, "Mailmux");

  g_autoptr(FlDartProject) project = fl_dart_project_new();
  fl_dart_project_set_dart_entrypoint_arguments(
      project, self->dart_entrypoint_arguments);

  FlView* view = fl_view_new(project);
  GdkRGBA background_color;
  // Background defaults to black, override it here if necessary, e.g. #00000000
  // for transparent.
  gdk_rgba_parse(&background_color, "#000000");
  fl_view_set_background_color(view, &background_color);
  gtk_widget_show(GTK_WIDGET(view));
  gtk_container_add(GTK_CONTAINER(window), GTK_WIDGET(view));

  // Show the window when Flutter renders.
  // Requires the view to be realized so we can start rendering.
  g_signal_connect_swapped(view, "first-frame", G_CALLBACK(first_frame_cb),
                           self);
  gtk_widget_realize(GTK_WIDGET(view));

  fl_register_plugins(FL_PLUGIN_REGISTRY(view));
  FlBinaryMessenger* messenger =
      fl_engine_get_binary_messenger(fl_view_get_engine(view));
  mail_view_register(messenger);
  secrets_register(messenger);
  g_autoptr(FlStandardMethodCodec) codec = fl_standard_method_codec_new();
  self->channel = fl_method_channel_new(messenger, "mailmux/window",
                                        FL_METHOD_CODEC(codec));
  fl_method_channel_set_method_call_handler(self->channel, window_call_cb, self,
                                            nullptr);

  self->device_color = fl_method_channel_new(
      messenger, "mailmux/device_color", FL_METHOD_CODEC(codec));
  fl_method_channel_set_method_call_handler(
      self->device_color, device_color_call_cb, self, nullptr);

  self->outside = fl_method_channel_new(messenger, "mailmux/outside",
                                        FL_METHOD_CODEC(codec));
  fl_method_channel_set_method_call_handler(self->outside, outside_call_cb,
                                            self, nullptr);

  gtk_widget_grab_focus(GTK_WIDGET(view));
}

// Implements GApplication::local_command_line.
static gboolean my_application_local_command_line(GApplication* application,
                                                  gchar*** arguments,
                                                  int* exit_status) {
  MyApplication* self = MY_APPLICATION(application);
  // Strip out the first argument as it is the binary name.
  self->dart_entrypoint_arguments = g_strdupv(*arguments + 1);

  g_autoptr(GError) error = nullptr;
  if (!g_application_register(application, nullptr, &error)) {
    g_warning("Failed to register: %s", error->message);
    *exit_status = 1;
    return TRUE;
  }

  *exit_status = 0;
  gchar** args = self->dart_entrypoint_arguments;
  const bool remote = g_application_get_is_remote(application);
  if (g_strv_contains(args, "--quit")) {
    if (remote) {
      g_action_group_activate_action(G_ACTION_GROUP(application), "quit",
                                     nullptr);
    }
    return TRUE;
  }
  self->background = g_strv_contains(args, "--background");
  for (gchar** a = args; *a != nullptr; a++) {
    if (g_ascii_strncasecmp(*a, "mailto:", 7) == 0 &&
        g_utf8_validate(*a, -1, nullptr)) {
      g_action_group_activate_action(G_ACTION_GROUP(application), "mailto",
                                     g_variant_new_string(*a));
      break;
    }
  }
  if (!(self->background && remote)) {
    g_application_activate(application);
  }

  return TRUE;
}

// Implements GApplication::startup.
static void my_application_startup(GApplication* application) {
  G_APPLICATION_CLASS(my_application_parent_class)->startup(application);

  g_autoptr(GSimpleAction) quit = g_simple_action_new("quit", nullptr);
  g_signal_connect_swapped(quit, "activate", G_CALLBACK(g_application_quit),
                           application);
  g_action_map_add_action(G_ACTION_MAP(application), G_ACTION(quit));
  g_autoptr(GSimpleAction) mailto =
      g_simple_action_new("mailto", G_VARIANT_TYPE_STRING);
  g_signal_connect(mailto, "activate", G_CALLBACK(mailto_cb), application);
  g_action_map_add_action(G_ACTION_MAP(application), G_ACTION(mailto));
  const gchar* keys[] = {"<Control>q", nullptr};
  gtk_application_set_accels_for_action(GTK_APPLICATION(application),
                                        "app.quit", keys);
}

// Implements GApplication::shutdown.
static void my_application_shutdown(GApplication* application) {
  // MyApplication* self = MY_APPLICATION(object);

  // Perform any actions required at application shutdown.

  G_APPLICATION_CLASS(my_application_parent_class)->shutdown(application);
}

// Implements GObject::dispose.
static void my_application_dispose(GObject* object) {
  MyApplication* self = MY_APPLICATION(object);
  g_clear_pointer(&self->dart_entrypoint_arguments, g_strfreev);
  g_clear_object(&self->channel);
  g_clear_object(&self->device_color);
  g_clear_object(&self->outside);
  g_clear_pointer(&self->mailto, g_free);
  G_OBJECT_CLASS(my_application_parent_class)->dispose(object);
}

static void my_application_class_init(MyApplicationClass* klass) {
  G_APPLICATION_CLASS(klass)->activate = my_application_activate;
  G_APPLICATION_CLASS(klass)->local_command_line =
      my_application_local_command_line;
  G_APPLICATION_CLASS(klass)->startup = my_application_startup;
  G_APPLICATION_CLASS(klass)->shutdown = my_application_shutdown;
  G_OBJECT_CLASS(klass)->dispose = my_application_dispose;
}

static void my_application_init(MyApplication* self) {}

MyApplication* my_application_new() {
  // Set the program name to the application ID, which helps various systems
  // like GTK and desktop environments map this running application to its
  // corresponding .desktop file. This ensures better integration by allowing
  // the application to be recognized beyond its binary name.
  g_set_prgname(APPLICATION_ID);

  return MY_APPLICATION(g_object_new(my_application_get_type(),
                                     "application-id", APPLICATION_ID, nullptr));
}
