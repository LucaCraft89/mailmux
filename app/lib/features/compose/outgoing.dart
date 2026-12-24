import 'dart:convert';
import 'dart:typed_data';

import 'package:markdown/markdown.dart' as md;

import '../../core/api/models.dart';

/// How the body is written. Markdown and HTML are sent as HTML with a plain
/// text alternative; plain is sent as text only.
enum BodyFormat {
  markdown,
  html,
  plain;

  static BodyFormat parse(String? s) =>
      values.firstWhere((f) => f.name == s, orElse: () => BodyFormat.plain);
}

/// What a message carries once rendered for sending.
class Outgoing {
  const Outgoing({required this.text, this.html, this.attachments = const []});
  final String text;
  final String? html;

  /// Every file, `inline` set for those the HTML shows.
  final List<Attachment> attachments;
}

/// Images in the source point at uploads as `upload:{id}`.
final _uploadRef = RegExp(r'upload:([0-9a-fA-F-]{36})');
final _mdImage = RegExp(r'!\[([^\]]*)\]\(upload:[0-9a-fA-F-]{36}\)');

String uploadRef(String id) => 'upload:$id';
String contentIdFor(String uploadId) => '$uploadId@mailmux';

/// Single newlines are line breaks, as people expect in mail.
class _HardBreak extends md.InlineSyntax {
  _HardBreak() : super(r'\n');
  @override
  bool onMatch(md.InlineParser parser, Match match) {
    parser.addNode(md.Element.empty('br'));
    return true;
  }
}

String markdownToHtml(String source) => md.markdownToHtml(
  source,
  extensionSet: md.ExtensionSet.gitHubWeb,
  inlineSyntaxes: [_HardBreak()],
);

/// Inline styles, since many mail clients drop `<style>` blocks.
String _styleTags(String html) => html
    .replaceAll(
      '<pre>',
      '<pre style="background:#f6f8fa;padding:12px;border-radius:6px;'
          'overflow:auto;font-family:ui-monospace,Menlo,Consolas,monospace;'
          'font-size:13px">',
    )
    .replaceAll(
      '<code>',
      '<code style="background:#f6f8fa;padding:1px 4px;border-radius:4px;'
          'font-family:ui-monospace,Menlo,Consolas,monospace;font-size:13px">',
    )
    .replaceAll(
      '<blockquote>',
      '<blockquote style="margin:0 0 0 4px;padding-left:12px;'
          'border-left:3px solid #d0d7de;color:#57606a">',
    );

/// Plain [text] from elsewhere as source in [format]: it shows as written,
/// never as markup or an image.
String writtenText(String text, BodyFormat format) => switch (format) {
  BodyFormat.plain => text,
  BodyFormat.markdown => text.replaceAll('<', r'\<').replaceAll('![', r'\!\['),
  BodyFormat.html => [
    for (final p in text.split(RegExp(r'\n\s*\n')))
      '<p>${const HtmlEscape(HtmlEscapeMode.element).convert(p.trim()).replaceAll('\n', '<br>\n')}</p>\n',
  ].join(),
};

String _sourceToHtml(String source, BodyFormat format) => switch (format) {
  // A signature's `-- ` line would make the text above it a heading.
  BodyFormat.markdown => _styleTags(
    markdownToHtml(
      source.replaceAll(RegExp(r'^-- $', multiLine: true), r'\-- '),
    ),
  ),
  BodyFormat.html => source,
  BodyFormat.plain =>
    '<div style="white-space:pre-wrap">${const HtmlEscape().convert(source)}</div>',
};

/// Rough text alternative of HTML: block ends become newlines, tags go.
String htmlToText(String html) {
  var s = html
      .replaceAll(RegExp(r'<(script|style)[^>]*>.*?</\1>', dotAll: true), '')
      .replaceAll(RegExp(r'<br\s*/?>', caseSensitive: false), '\n')
      .replaceAll(
        RegExp(r'</(p|div|li|h[1-6]|blockquote|pre|tr)>', caseSensitive: false),
        '\n',
      )
      .replaceAll(RegExp(r'<li[^>]*>', caseSensitive: false), '• ')
      .replaceAllMapped(
        RegExp(r'<img[^>]*alt="([^"]*)"[^>]*>', caseSensitive: false),
        (m) => '[${m[1]}]',
      )
      .replaceAll(RegExp(r'<[^>]+>'), '');
  const entities = {
    '&nbsp;': ' ',
    '&lt;': '<',
    '&gt;': '>',
    '&quot;': '"',
    '&#39;': "'",
    '&amp;': '&',
  };
  entities.forEach((k, v) => s = s.replaceAll(k, v));
  return s.replaceAll(RegExp(r'\n{3,}'), '\n\n').trim();
}

/// Renders the body for sending: inline images become `cid:` references and
/// are flagged inline; the other files stay attachments.
Outgoing renderOutgoing(
  String source,
  BodyFormat format,
  List<Attachment> files,
) {
  if (format == BodyFormat.plain) {
    return Outgoing(
      text: source,
      attachments: [for (final f in files) f.copyWith(inline: false)],
    );
  }
  final shown = {for (final m in _uploadRef.allMatches(source)) m[1]!};
  final html = _sourceToHtml(
    source,
    format,
  ).replaceAllMapped(_uploadRef, (m) => 'cid:${contentIdFor(m[1]!)}');
  final text = format == BodyFormat.markdown
      ? source.replaceAllMapped(_mdImage, (m) => '[${m[1]}]')
      : htmlToText(html);
  return Outgoing(
    text: text,
    html: html,
    attachments: [
      for (final f in files) f.copyWith(inline: shown.contains(f.uploadId)),
    ],
  );
}

/// HTML for the preview pane: uploads shown from [bytes] as data: URIs
/// (the sandbox allows no other images). Unknown ones show their alt text.
String previewHtml(
  String source,
  BodyFormat format,
  Map<String, Uint8List> bytes,
  Map<String, String> types,
) => _sourceToHtml(source, format).replaceAllMapped(_uploadRef, (m) {
  final b = bytes[m[1]];
  if (b == null) return '';
  return 'data:${types[m[1]] ?? 'image/png'};base64,${base64Encode(b)}';
});

/// Upload ids an edit removed from the body, so the composer can drop
/// images deleted from the text.
Set<String> referencedUploads(String source) => {
  for (final m in _uploadRef.allMatches(source)) m[1]!,
};
