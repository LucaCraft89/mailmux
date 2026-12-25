#include "secrets.h"

#include <libsecret/secret.h>

#include <cstring>

namespace {

const SecretSchema kSchema = {
    APPLICATION_ID,
    SECRET_SCHEMA_NONE,
    {{"key", SECRET_SCHEMA_ATTRIBUTE_STRING},
     {nullptr, SECRET_SCHEMA_ATTRIBUTE_STRING}},
    0, nullptr, nullptr, nullptr, nullptr, nullptr, nullptr, nullptr};

void answer(FlMethodCall* call, const char* value, const GError* error) {
  if (error != nullptr) {
    fl_method_call_respond_error(call, "keyring", error->message, nullptr,
                                 nullptr);
  } else {
    g_autoptr(FlValue) v =
        value == nullptr ? fl_value_new_null() : fl_value_new_string(value);
    fl_method_call_respond_success(call, v, nullptr);
  }
  g_object_unref(call);
}

void on_call(FlMethodChannel*, FlMethodCall* call, gpointer) {
  const gchar* name = fl_method_call_get_name(call);
  FlValue* args = fl_method_call_get_args(call);
  FlValue* key = fl_value_lookup_string(args, "key");
  FlValue* value = fl_value_lookup_string(args, "value");
  if (key == nullptr) {
    fl_method_call_respond_not_implemented(call, nullptr);
    return;
  }
  const gchar* k = fl_value_get_string(key);
  g_object_ref(call);  // Until it is answered.
  if (strcmp(name, "read") == 0) {
    secret_password_lookup(
        &kSchema, nullptr,
        [](GObject*, GAsyncResult* result, gpointer data) {
          g_autoptr(GError) error = nullptr;
          gchar* found = secret_password_lookup_finish(result, &error);
          answer(FL_METHOD_CALL(data), found, error);
          secret_password_free(found);
        },
        call, "key", k, nullptr);
  } else if (strcmp(name, "write") == 0 && value != nullptr) {
    secret_password_store(
        &kSchema, SECRET_COLLECTION_DEFAULT, "Mailmux",
        fl_value_get_string(value), nullptr,
        [](GObject*, GAsyncResult* result, gpointer data) {
          g_autoptr(GError) error = nullptr;
          secret_password_store_finish(result, &error);
          answer(FL_METHOD_CALL(data), nullptr, error);
        },
        call, "key", k, nullptr);
  } else if (strcmp(name, "delete") == 0) {
    secret_password_clear(
        &kSchema, nullptr,
        [](GObject*, GAsyncResult* result, gpointer data) {
          g_autoptr(GError) error = nullptr;
          secret_password_clear_finish(result, &error);
          answer(FL_METHOD_CALL(data), nullptr, error);
        },
        call, "key", k, nullptr);
  } else {
    fl_method_call_respond_not_implemented(call, nullptr);
    g_object_unref(call);
  }
}

}  // namespace

void secrets_register(FlBinaryMessenger* messenger) {
  g_autoptr(FlStandardMethodCodec) codec = fl_standard_method_codec_new();
  static FlMethodChannel* channel = fl_method_channel_new(
      messenger, "mailmux/secrets", FL_METHOD_CODEC(codec));
  fl_method_channel_set_method_call_handler(channel, on_call, nullptr,
                                            nullptr);
}
