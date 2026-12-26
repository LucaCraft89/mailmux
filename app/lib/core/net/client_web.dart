import 'package:http/http.dart' as http;

/// The browser looks after its connections.
http.Client createClient() => http.Client();
