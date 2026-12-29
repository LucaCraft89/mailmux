import 'dart:convert';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/core/api/models.dart';
import 'package:mailmux/core/prefs/ui_prefs.dart';
import 'package:mailmux/features/accounts/accounts_controller.dart';
import 'package:mailmux/core/widgets/sender_avatar.dart';
import 'package:mailmux/features/accounts/address_marks.dart';
import 'package:mailmux/features/mail/mail_view.dart';
import 'package:mailmux/features/settings/customize_screen.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

class _Four extends AccountsController {
  @override
  Future<List<Account>> build() async => [
    for (var i = 0; i < 4; i++)
      Account.fromJson({
        ...accountJson(),
        'id': 'x$i',
        'email': 'me$i@example.com',
        'aliases': ['a$i@example.com'],
      }),
  ];
}

void main() {
  late List<http.Request> requests;
  late Map<String, dynamic> prefs;

  http.Response route(http.Request req) {
    final p = req.url.path;
    if (p == '/api/v1/prefs') {
      if (req.method == 'PATCH') {
        prefs =
            mergePatch(prefs, jsonDecode(req.body))! as Map<String, dynamic>;
      }
      return jsonResponse({'revision': 1, 'doc': prefs});
    }
    return switch (p) {
      '/api/v1/setup' => jsonResponse({'needs_setup': false}),
      '/api/v1/auth/me' => jsonResponse(meJson()),
      '/api/v1/accounts' => jsonResponse([
        {
          ...accountJson(),
          'aliases': ['shop@example.com'],
        },
      ]),
      '/api/v1/unread' => jsonResponse({
        'total': 3,
        'accounts': {accountId: 3},
        'addresses': {
          accountId: {'shop@example.com': 2},
        },
      }),
      '/api/v1/threads' => jsonResponse([
        {
          ...threadJson('t', 'For the shop', flagged: true),
          'own': {'account_id': accountId, 'address': 'shop@example.com'},
        },
      ]),
      _ => jsonResponse(<Object>[]),
    };
  }

  setUp(() {
    requests = [];
    prefs = {};
  });

  Future<void> start(WidgetTester tester) async {
    await pumpApp(
      tester,
      stored: {
        'server_url': 'https://mail.example.com',
        'session_token': 'tok',
      },
      handler: route,
      requests: requests,
    );
    await settle(tester);
  }

  AddressMark mark(WidgetTester tester) =>
      tester.widget(find.byKey(const Key('mark.t')));

  test('scopes of an address are kept', () {
    const s = AccountScope.address('a1', 'shop@example.com');
    expect(AccountScope.decode(s.encode()), s);
    expect(s == const AccountScope.account('a1'), isFalse);
  });

  test('addresses get colours of their own', () async {
    final c = ProviderContainer(
      overrides: [
        pickedColorsProvider.overrideWithValue(const {}),
        accountsProvider.overrideWith(_Four.new),
      ],
    );
    addTearDown(c.dispose);
    final accounts = await c.read(accountsProvider.future);
    final colors = c.read(addressColorsProvider);
    expect({
      for (final a in accounts) ...[
        colors.of(a),
        colors.of(a, a.aliases.single),
      ],
    }, hasLength(8));
    expect({
      for (final a in accounts) ...[
        colors.shapeOf(a).shape,
        colors.shapeOf(a, a.aliases.single).shape,
      ],
    }, hasLength(8));
  });

  testWidgets('an alias has its own inbox and sends as itself', (tester) async {
    await start(tester);
    await tester.tap(find.byKey(const Key('scope.button')));
    await settle(tester);
    final row = find.byKey(
      const Key('scope.address:$accountId:shop@example.com'),
    );
    expect(find.descendant(of: row, matching: find.text('2')), findsOneWidget);
    await tester.tap(row);
    await settle(tester);
    final q = requests
        .lastWhere((r) => r.url.path == '/api/v1/threads')
        .url
        .queryParameters;
    expect(q['account'], accountId);
    expect(q['address'], 'shop@example.com');
    // One address only: nothing to tell apart.
    expect(mark(tester).color, isNull);

    await tester.tap(find.byType(FloatingActionButton));
    await settle(tester);
    expect(find.textContaining('shop@example.com'), findsWidgets);
    expect(
      tester
          .widgetList<DropdownButtonFormField<(String, String?)>>(
            find.byType(DropdownButtonFormField<(String, String?)>),
          )
          .single
          .initialValue,
      (accountId, 'shop@example.com'),
    );
    await tester.pumpWidget(const SizedBox());
    await tester.pump(const Duration(minutes: 1));
  });

  testWidgets('rows show the colour and settings change it', (tester) async {
    await start(tester);
    expect(mark(tester).style, defaultMarks);
    expect(mark(tester).color, isNotNull);

    final nav = tester.state<NavigatorState>(find.byType(Navigator).first);
    nav.push(
      MaterialPageRoute<void>(
        builder: (_) =>
            const Scaffold(body: SingleChildScrollView(child: MarksPanel())),
      ),
    );
    await settle(tester);
    await tester.tap(find.byKey(const Key('customize.marks.fade')));
    await tester.tap(find.byKey(const Key('customize.marks.dot')));
    await tester.tap(find.byKey(const Key('customize.marks.shape')));
    await settle(tester);
    await tester.tap(find.byKey(const Key('customize.mark.shop@example.com')));
    await settle(tester);
    await tester.enterText(find.byKey(const Key('theme.hex')), '#12ab');
    await tester.pump();
    expect(
      tester
          .widget<FilledButton>(find.byKey(const Key('theme.useColor')))
          .onPressed,
      isNull,
    );
    await tester.enterText(find.byKey(const Key('theme.hex')), '#12ab34');
    await tester.pump();
    await tester.tap(find.byKey(const Key('theme.useColor')));
    await settle(tester);
    nav.pop();
    await settle(tester);
    expect(mark(tester).color, const Color(0xFF12AB34));
    expect(mark(tester).style, {MarkStyle.bar, MarkStyle.dot, MarkStyle.shape});
    final avatar = tester.widget<SenderAvatar>(
      find.byKey(const Key('avatar.t')),
    );
    expect(avatar.shape?.color, const Color(0xFF12AB34));
    await tester.pump(const Duration(seconds: 5));
    expect(prefs['marks'], {
      'style': ['bar', 'dot', 'shape'],
      'colors': {'shop@example.com': '#12ab34'},
    });
  });

  testWidgets('Starred lists what has a star', (tester) async {
    await start(tester);
    await tester.tap(find.byKey(const Key('drawer.folder.starred')));
    await settle(tester);
    final q = requests
        .lastWhere((r) => r.url.path == '/api/v1/threads')
        .url
        .queryParameters;
    expect(q['starred'], 'true');
    expect(q.containsKey('role'), isFalse);
    expect(find.text('For the shop'), findsOneWidget);
  });
}
