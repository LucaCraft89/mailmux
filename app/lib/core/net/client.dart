import 'package:http/http.dart' as http;

import 'client_web.dart' if (dart.library.io) 'client_io.dart' as impl;

/// A client whose kept-alive connections can be given up. Those from before
/// the app was in the background may be dead without the system saying so.
abstract interface class RenewableClient implements http.Client {
  /// New connections from now on; requests under way go on undisturbed.
  void renew();
}

http.Client createClient() => impl.createClient();
