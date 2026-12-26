import 'dart:io';

import 'package:http/http.dart' as http;
import 'package:http/io_client.dart';

import 'client.dart';

http.Client createClient() => IoRenewableClient();

class IoRenewableClient extends http.BaseClient implements RenewableClient {
  HttpClient _io = _make();
  late IOClient _client = IOClient(_io);

  static HttpClient _make() =>
      HttpClient()..connectionTimeout = const Duration(seconds: 15);

  @override
  Future<http.StreamedResponse> send(http.BaseRequest request) =>
      _client.send(request);

  @override
  void renew() {
    // Not IOClient.close, which breaks off what is under way.
    _io.close();
    _io = _make();
    _client = IOClient(_io);
  }

  @override
  void close() => _client.close();
}
