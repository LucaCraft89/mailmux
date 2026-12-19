import 'package:fake_async/fake_async.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:mailmux/core/toast/toast.dart';
import 'package:mailmux/features/compose/send_toasts.dart';
import 'package:material_ui/material_ui.dart';

void main() {
  test('at most three; work in progress outlives routine toasts', () {
    final c = ProviderContainer();
    addTearDown(c.dispose);
    final t = c.read(toastsProvider.notifier);
    t.show('sending', tone: ToastTone.progress, sticky: true);
    t.show('a');
    t.show('b');
    t.show('c');
    expect(c.read(toastsProvider).map((x) => x.message), ['c', 'b', 'sending']);
  });

  test('a toast with the same key replaces the old one', () {
    final c = ProviderContainer();
    addTearDown(c.dispose);
    final t = c.read(toastsProvider.notifier);
    t.show('archived 1', key: const Key('k'));
    t.show('other');
    t.show('archived 2', key: const Key('k'));
    expect(c.read(toastsProvider).map((x) => x.message), [
      'archived 2',
      'other',
    ]);
  });

  test('toasts time out, not while paused, and restart on update', () {
    fakeAsync((async) {
      final c = ProviderContainer();
      final t = c.read(toastsProvider.notifier);
      final id = t.show('hello', duration: const Duration(seconds: 4));
      async.elapse(const Duration(seconds: 3));
      t.pause();
      async.elapse(const Duration(seconds: 10));
      expect(c.read(toastsProvider), hasLength(1));
      t.resume();
      async.elapse(const Duration(milliseconds: 900));
      expect(c.read(toastsProvider), hasLength(1));
      t.update(id, (o) => o.copyWith(message: 'again'));
      async.elapse(const Duration(seconds: 3));
      expect(c.read(toastsProvider).single.message, 'again');
      async.elapse(const Duration(seconds: 2));
      expect(c.read(toastsProvider), isEmpty);
      c.dispose();
    });
  });

  test('send errors lose the server\'s wrapping', () {
    expect(
      shortError(
        'upstream provider error: transient error: connection refused',
      ),
      'connection refused',
    );
    expect(shortError(null), '');
  });
}
