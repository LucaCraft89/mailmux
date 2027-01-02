import 'dart:convert';
import 'dart:typed_data';

import 'package:flutter_riverpod/misc.dart' show Override;
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/features/compose/body_editor.dart';
import 'package:mailmux/features/settings/contacts_screen.dart';
import 'package:mailmux/features/shell/home_shell.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  late List<http.Request> writes;
  late List<Map<String, dynamic>> book;
  late List<Uri> queries;
  late List<Map<String, dynamic>> groups;
  late List<List<Map<String, dynamic>>> same;

  setUp(() {
    writes = [];
    queries = [];
    same = [];
    groups = [
      {
        'id': 'g1',
        'name': 'Climbing',
        'members': ['anna@example.com', 'luca.b@example.org'],
      },
    ];
    book = [
      {
        'email': 'anna@example.com',
        'name': 'Anna Rossi',
        'sent_count': 4,
        'recv_count': 7,
        'saved': true,
      },
      {
        'email': 'news@shop.example',
        'name': '',
        'sent_count': 0,
        'recv_count': 12,
        'saved': false,
      },
    ];
  });

  http.Response route(http.Request req) {
    final p = req.url.path;
    if (req.method != 'GET') writes.add(req);
    if (p == '/api/v1/contacts/book') {
      queries.add(req.url);
      final q = req.url.queryParameters['q'] ?? '';
      final saved = req.url.queryParameters['saved'] == 'true';
      return jsonResponse(
        book
            .where((c) => !saved || c['saved'] == true)
            .where(
              (c) =>
                  req.url.queryParameters['written'] != 'true' ||
                  (c['sent_count']! as int) > 0,
            )
            .where(
              (c) =>
                  q.isEmpty ||
                  '${c['email']} ${c['name']}'.toLowerCase().contains(q),
            )
            .toList(),
      );
    }
    if (p == '/api/v1/contact-groups' && req.method == 'GET') {
      return jsonResponse(groups);
    }
    if (p == '/api/v1/contact-groups' && req.method == 'POST') {
      final g = {'id': 'g2', ...(jsonDecode(req.body) as Map<String, dynamic>)};
      groups.add(g);
      return jsonResponse(g);
    }
    if (p.startsWith('/api/v1/contact-groups/')) {
      final id = p.split('/').last;
      final i = groups.indexWhere((g) => g['id'] == id);
      if (req.method == 'DELETE') {
        groups.removeAt(i);
        return jsonResponse({'ok': true});
      }
      groups[i] = {
        ...groups[i],
        ...(jsonDecode(req.body) as Map<String, dynamic>),
      };
      return jsonResponse(groups[i]);
    }
    if (p == '/api/v1/prefs') {
      return jsonResponse({
        'revision': 1,
        'doc': req.method == 'GET' ? {} : jsonDecode(req.body),
      });
    }
    if (p == '/api/v1/contacts/duplicates') return jsonResponse(same);
    if (p == '/api/v1/contacts/export') {
      return http.Response('cards ${req.url.query}', 200);
    }
    if (p == '/api/v1/contacts/import') {
      return jsonResponse({'imported': 2, 'duplicates': 0});
    }
    if (p.startsWith('/api/v1/contacts/')) {
      final email = Uri.decodeComponent(p.split('/').last);
      if (req.method == 'DELETE') {
        book.removeWhere((c) => c['email'] == email);
        return jsonResponse({'ok': true});
      }
      same = [];
      final name = (jsonDecode(req.body) as Map)['name'] as String;
      book.removeWhere((c) => c['email'] == email);
      final c = {
        'email': email,
        'name': name,
        'sent_count': 0,
        'recv_count': 0,
        'saved': true,
      };
      book.add(c);
      return jsonResponse(c);
    }
    return switch (p) {
      '/api/v1/setup' => jsonResponse({'needs_setup': false}),
      '/api/v1/auth/me' => jsonResponse(meJson()),
      '/api/v1/accounts' => jsonResponse([accountJson()]),
      '/api/v1/mailboxes' => jsonResponse([]),
      '/api/v1/threads' => jsonResponse([]),
      _ => jsonResponse({'error': 'not found'}, 404),
    };
  }

  Future<void> open(
    WidgetTester tester, {
    List<Override> overrides = const [],
  }) async {
    await pumpApp(
      tester,
      overrides: overrides,
      stored: {'server_url': 'https://mail.example.com', 'session_token': 't'},
      handler: route,
    );
    Navigator.of(tester.element(find.byType(HomeShell)))
        .push(MaterialPageRoute<void>(builder: (_) => const ContactsScreen()));
    await settle(tester);
  }

  testWidgets('lists, filters, searches, edits and removes contacts', (
    tester,
  ) async {
    await open(tester);
    expect(find.text('Anna Rossi'), findsOneWidget);
    expect(textContaining('4 sent · 7 received'), findsWidgets);
    expect(find.text('news@shop.example'), findsOneWidget);

    await tester.tap(find.text('Saved').first);
    await settle(tester);
    expect(find.text('news@shop.example'), findsNothing);
    expect(queries.last.queryParameters['saved'], 'true');
    await tester.tap(find.text('Written to'));
    await settle(tester);
    expect(queries.last.queryParameters['written'], 'true');
    expect(queries.last.queryParameters['saved'], 'false');
    expect(find.text('Anna Rossi'), findsOneWidget);
    expect(find.text('news@shop.example'), findsNothing);
    await tester.tap(find.text('Everyone'));
    await settle(tester);

    await tester.enterText(find.byKey(const Key('contacts.search')), 'shop');
    await tester.pump(const Duration(milliseconds: 300));
    await settle(tester);
    expect(queries.last.queryParameters['q'], 'shop');
    expect(find.text('Anna Rossi'), findsNothing);

    // Name a contact picked up from mail.
    await tester.tap(find.byKey(const Key('contacts.row.news@shop.example')));
    await settle(tester);
    expect(find.text('Edit contact'), findsOneWidget);
    await tester.enterText(find.byKey(const Key('contacts.name')), 'The Shop');
    await tester.tap(find.byKey(const Key('contacts.save')));
    await settle(tester);
    expect(writes.single.method, 'PUT');
    expect(writes.single.url.path, '/api/v1/contacts/news%40shop.example');
    expect(jsonDecode(writes.single.body), {'name': 'The Shop'});
    expect(find.text('The Shop'), findsOneWidget);

    await tester.tap(
      find.byKey(const Key('contacts.remove.news@shop.example')),
    );
    await settle(tester);
    expect(writes.last.method, 'DELETE');
    expect(find.text('The Shop'), findsNothing);
    await tester.tap(find.text('Undo'));
    await settle(tester);
    expect(writes.last.method, 'PUT');
    expect(jsonDecode(writes.last.body), containsPair('name', 'The Shop'));
    expect(find.text('The Shop'), findsOneWidget);
  });

  testWidgets('adds a contact, checking the address', (tester) async {
    await open(tester);
    await tester.tap(find.byKey(const Key('contacts.add')));
    await settle(tester);
    await tester.enterText(find.byKey(const Key('contacts.name')), 'Marco');
    await tester.enterText(find.byKey(const Key('contacts.email')), 'marco');
    await tester.tap(find.byKey(const Key('contacts.save')));
    await settle(tester);
    expect(find.text('Enter an email address'), findsOneWidget);
    expect(writes, isEmpty);
    await tester.enterText(
      find.byKey(const Key('contacts.email')),
      ' Marco@Example.org ',
    );
    await tester.tap(find.byKey(const Key('contacts.save')));
    await settle(tester);
    expect(writes.single.url.path, '/api/v1/contacts/marco%40example.org');
    expect(find.text('Marco'), findsOneWidget);
  });

  testWidgets('duplicates merge under the chosen address', (tester) async {
    Map<String, dynamic> c(String email, String name) => {
      'email': email,
      'name': name,
      'sent_count': 1,
      'recv_count': 0,
      'saved': true,
      'others': email.startsWith('anna@') ? ['a@old.example'] : <String>[],
    };
    same = [
      [
        c('anna@example.com', 'Anna Rossi'),
        c('a.rossi@w.example', 'Rossi Anna'),
      ],
      [c('info@a.example', 'Info Desk'), c('info@b.example', 'Info Desk')],
    ];
    await open(tester);
    await tester.tap(find.text('2 possible duplicates'));
    await settle(tester);
    await tester.tap(find.byKey(const Key('duplicates.apart.info@a.example')));
    await settle(tester);
    expect(find.text('Info Desk'), findsNothing);
    await tester.tap(
      find.byKey(const Key('duplicates.main.a.rossi@w.example')),
    );
    await settle(tester, 4);
    await tester.tap(
      find.byKey(const Key('duplicates.merge.anna@example.com')),
    );
    await settle(tester);
    final put = writes.firstWhere((w) => w.url.path.contains('/contacts/'));
    expect(put.url.path, '/api/v1/contacts/a.rossi%40w.example');
    expect(jsonDecode(put.body), {
      'name': 'Rossi Anna',
      'others': ['anna@example.com', 'a@old.example'],
    });
    expect(find.text('No duplicates left.'), findsOneWidget);
  });

  testWidgets('a contact takes other addresses', (tester) async {
    await open(tester);
    await tester.tap(find.byKey(const Key('contacts.row.anna@example.com')));
    await settle(tester);
    await tester.enterText(
      find.descendant(
        of: find.byKey(const Key('contacts.others')),
        matching: find.byType(TextField),
      ),
      'anna@work.example ',
    );
    await settle(tester);
    await tester.ensureVisible(find.byKey(const Key('contacts.save')));
    await tester.tap(find.byKey(const Key('contacts.save')));
    await settle(tester);
    expect(jsonDecode(writes.single.body), {
      'name': 'Anna Rossi',
      'others': ['anna@work.example'],
    });
  });

  testWidgets('imports a vCard file', (tester) async {
    Uint8List? old;
    var file = 'BEGIN:VCARD\nFN:A\nEMAIL:a@x.example\nEND:VCARD\n';
    await open(
      tester,
      overrides: [
        filePickerProvider.overrideWithValue(
          ({required images}) async => [
            PickedFile(
              'contacts.vcf',
              old ?? Uint8List.fromList(utf8.encode(file)),
              'text/vcard',
            ),
          ],
        ),
      ],
    );
    await tester.tap(find.byKey(const Key('contacts.import')));
    await settle(tester);
    expect(jsonDecode(writes.single.body), {'text': file});
    expect(textContaining('2 contacts imported'), findsWidgets);

    // Not UTF-8: the server reads the file itself.
    old = latin1.encode('BEGIN:VCARD\nFN:Nicolò\nEMAIL:n@x.example\n');
    await tester.tap(find.byKey(const Key('contacts.import')));
    await settle(tester);
    expect(jsonDecode(writes.last.body), {'data': base64Encode(old)});
    writes.removeLast();

    old = null;
    file = 'not a card';
    await tester.tap(find.byKey(const Key('contacts.import')));
    await settle(tester);
    expect(writes, hasLength(1));
    expect(textContaining('not a vCard'), findsWidgets);
  });

  testWidgets('saves the list on screen as a file', (tester) async {
    final got = <String, String>{};
    await open(
      tester,
      overrides: [
        contactsSaverProvider.overrideWithValue((name, bytes) async {
          got[name] = utf8.decode(bytes);
          return '/home/x/$name';
        }),
      ],
    );
    await tester.tap(find.text('Saved'));
    await settle(tester);
    await tester.tap(find.byKey(const Key('contacts.export')));
    await settle(tester);
    expect(got, {'contacts.vcf': 'cards saved=true'});
    expect(textContaining('/home/x/contacts.vcf'), findsWidgets);
  });

  testWidgets('groups: list, create, edit members, delete', (tester) async {
    await open(tester);
    await tester.tap(find.text('Groups'));
    await settle(tester);
    expect(find.text('Climbing'), findsOneWidget);
    expect(textContaining('2 members · anna@example.com'), findsWidgets);
    expect(find.byKey(const Key('contacts.add')), findsNothing);

    await tester.tap(find.byKey(const Key('groups.add')));
    await settle(tester);
    await tester.tap(find.byKey(const Key('groups.save')));
    await settle(tester);
    expect(find.text('Give the group a name'), findsOneWidget);
    await tester.enterText(find.byKey(const Key('groups.name')), ' Family ');
    final members = find.descendant(
      of: find.byKey(const Key('groups.members')),
      matching: find.byType(TextField),
    );
    await tester.enterText(members, 'Mum@Example.org, dad@example.org');
    await tester.tap(find.byKey(const Key('groups.save')));
    await settle(tester);
    expect(writes.single.method, 'POST');
    expect(jsonDecode(writes.single.body), {
      'name': 'Family',
      'members': ['mum@example.org', 'dad@example.org'],
    });
    expect(find.text('Family'), findsOneWidget);

    // Remove a member of the first group.
    await tester.tap(find.byKey(const Key('groups.row.g1')));
    await settle(tester);
    await tester.tap(
      find.descendant(
        of: find.byKey(const Key('chip.luca.b@example.org')),
        matching: find.byTooltip('Remove'),
      ),
    );
    await settle(tester);
    await tester.tap(find.byKey(const Key('groups.save')));
    await settle(tester);
    expect(writes.last.method, 'PATCH');
    expect(jsonDecode(writes.last.body), {
      'name': 'Climbing',
      'members': ['anna@example.com'],
    });

    await tester.tap(find.byKey(const Key('groups.row.g1')));
    await settle(tester);
    await tester.tap(find.byKey(const Key('groups.delete')));
    await settle(tester);
    expect(writes.last.method, 'DELETE');
    expect(find.text('Climbing'), findsNothing);
  });
}
