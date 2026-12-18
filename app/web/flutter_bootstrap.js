{{flutter_js}}
{{flutter_build_config}}

// Load the app without Flutter's (deprecated) service worker. Mailmux
// registers its own worker, push_sw.js, at the same scope when notifications
// are turned on; the default bootstrap would replace it with
// flutter_service_worker.js as soon as any registration exists.
_flutter.loader.load();
