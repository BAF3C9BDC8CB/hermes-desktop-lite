// Agents (every gateway profile) and gateway group chats. Mirrors the
// desktop's src/agents.rs so both clients read and write the same
// `ui_meta["hermes-bots"]` block and the same `groups.*` rooms.

import 'dart:convert';

import 'package:crypto/crypto.dart';

import 'gateway.dart';
import 'mobile_locale.dart';

const botChatTitle = 'Bot Chat';
const agentMetaKey = 'hermes-bots';
const petBrainProfile = 'lite-pet';
const minRoomMembers = 2;
const maxRoomMembers = 6;
const roomLogPage = 200;

/// Swatches for an agent without a picture; also offered in the editor.
const agentColors = <int>[
  0x3e7bd6,
  0x3e8e83,
  0x8a5cc2,
  0xc2603e,
  0xb08a1c,
  0xc24a7a,
  0x4a6b8a,
  0x5c8a3e,
];

String _string(Object? map, String key) {
  if (map is Map && map[key] is String) return map[key] as String;
  return '';
}

double _number(Object? value) => value is num ? value.toDouble() : 0;

int? _unsigned(Object? value) => value is int && value >= 0
    ? value
    : (value is num && value >= 0 ? value.toInt() : null);

int? parseAgentColor(String value) {
  final hex = value.trim().replaceFirst(RegExp('^#+'), '');
  if (hex.length != 6) return null;
  return int.tryParse(hex, radix: 16);
}

String agentColorText(int color) =>
    '#${color.toRadixString(16).padLeft(6, '0')}';

class Agent {
  Agent({
    required this.name,
    required this.title,
    this.description = '',
    this.displayName = '',
    this.color,
    this.enlisted = false,
    this.hidden = false,
    this.isDefault = false,
    this.hasAvatar = false,
    this.model = '',
    this.provider = '',
    this.chat,
    this.chatTip,
    this.preview = '',
    this.lastActive = 0,
    this.previousNames = const [],
    this.working = false,
    Map<String, dynamic>? meta,
    this.metaRevision,
  }) : meta = meta ?? {};

  final String name;
  final String title;
  final String description;
  final String displayName;
  final int? color;

  /// The profile carries `ui_meta["hermes-bots"]` (made or edited as an agent).
  final bool enlisted;

  /// Left out of the agent lists; it keeps working and can still be @-tagged.
  final bool hidden;
  final bool isDefault;
  final bool hasAvatar;
  final String model;
  final String provider;

  /// The Bot Chat's registry id and its live compression tip.
  final String? chat;
  final String? chatTip;
  final String preview;
  final double lastActive;
  final List<String> previousNames;
  final bool working;
  final Map<String, dynamic> meta;
  final int? metaRevision;

  static Agent? fromWire(Json row, double now) {
    final name = _string(row, 'name').trim();
    if (name.isEmpty) return null;
    final uiMeta = row['ui_meta'];
    final rawMeta = uiMeta is Map ? uiMeta[agentMetaKey] : null;
    final enlisted = rawMeta is Map;
    final meta = enlisted
        ? Map<String, dynamic>.from(rawMeta)
        : <String, dynamic>{};
    String text(String key) =>
        meta[key] is String ? (meta[key] as String).trim() : '';
    final displayName = _string(row, 'display_name').trim();
    final isDefault = row['is_default'] == true;
    final title = text('title').isNotEmpty
        ? text('title')
        : displayName.isNotEmpty
        ? displayName
        : (isDefault && name == 'default' ? 'Hermes' : name);
    final description = text('description').isNotEmpty
        ? text('description')
        : _string(row, 'description').trim();
    final canonical = row['canonical_session'];
    final chat = _string(canonical, 'id');
    final tip = _string(canonical, 'resolved_id');
    final worker = row['worker_session'];
    final workerActive = worker is Map ? _number(worker['last_active']) : 0.0;
    final revisions = row['ui_meta_revisions'];
    return Agent(
      name: name,
      title: title,
      description: description,
      displayName: displayName,
      color: meta['color'] is String ? parseAgentColor(meta['color']) : null,
      enlisted: enlisted,
      // The pet's brain is hidden until someone shows it.
      hidden: meta['hidden'] is bool
          ? meta['hidden'] as bool
          : name == petBrainProfile,
      isDefault: isDefault,
      hasAvatar: row['has_avatar'] == true,
      model: _string(row, 'model').trim(),
      provider: _string(row, 'provider'),
      chat: chat.isEmpty ? null : chat,
      chatTip: tip.isEmpty ? null : tip,
      preview: chat.isEmpty ? '' : _string(canonical, 'preview'),
      lastActive: chat.isEmpty ? 0 : _number((canonical as Map)['last_active']),
      previousNames: [
        for (final value in (row['previous_names'] as List? ?? const []))
          if (value is String) value,
      ],
      // Workers heartbeat at least once a minute while they run.
      working: workerActive > 0 && now - workerActive < 90,
      meta: meta,
      metaRevision: revisions is Map
          ? (_unsigned(revisions[agentMetaKey]) ?? 0)
          : null,
    );
  }

  /// Colour for the initials badge: the agent's own, else one from its name.
  int get swatch {
    if (color case final int own) return own;
    var hash = 0;
    for (final byte in utf8.encode(name)) {
      hash = (hash * 31 + byte) & 0xffffffff;
    }
    return agentColors[hash % agentColors.length];
  }

  String get initial {
    for (final rune in title.runes) {
      final char = String.fromCharCode(rune);
      if (char.trim().isNotEmpty) return char.toUpperCase();
    }
    return '?';
  }

  bool isChat(String id) => chat == id || chatTip == id;

  /// The `profiles.configure` request that writes [fields] over this
  /// agent's block; a null value removes that key.
  Json metaPatch(Map<String, Object?> fields, {int? nowMs}) {
    final block = Map<String, dynamic>.from(meta)..remove('image');
    fields.forEach((key, value) {
      if (value == null) {
        block.remove(key);
      } else {
        block[key] = value;
      }
    });
    block.putIfAbsent(
      'created',
      () => nowMs ?? DateTime.now().millisecondsSinceEpoch,
    );
    block.putIfAbsent('title', () => title);
    return metaRequest(block);
  }

  Json metaRequest(Map<String, dynamic> block) => {
    'name': name,
    'ui_meta': {agentMetaKey: block},
    if (metaRevision != null)
      'ui_meta_expected_revisions': {agentMetaKey: metaRevision},
  };
}

/// The handle `message_agent` resolves: `hermes` for the default profile
/// unless a real profile already holds that name.
String agentHandle(String name, bool hermesTaken) =>
    name.trim().toLowerCase() == 'default' && !hermesTaken ? 'hermes' : name;

bool hermesTaken(Iterable<Agent> roster) =>
    roster.any((agent) => agent.name == 'hermes');

final _formChar = RegExp(r'[a-z0-9_-]');
final _alnum = RegExp(r'[A-Za-z0-9]');
final _tokenChar = RegExp(r'[A-Za-z0-9_-]');

bool _validForm(String form) =>
    form.isNotEmpty &&
    _alnum.hasMatch(form[0]) &&
    form.split('').every(_tokenChar.hasMatch);

/// Mention forms of a friendly name: a slug and a squashed form, ASCII only.
List<String> nameForms(String value) {
  final name = value.trim().toLowerCase();
  if (name.isEmpty) return const [];
  final slug = StringBuffer();
  final collapsed = StringBuffer();
  var lastDash = false;
  for (final rune in name.runes) {
    final char = String.fromCharCode(rune);
    if (char.length == 1 && _formChar.hasMatch(char)) {
      slug.write(char);
      collapsed.write(char);
      lastDash = char == '-';
    } else if (!lastDash) {
      slug.write('-');
      lastDash = true;
    }
  }
  final trimmed = slug.toString().replaceAll(RegExp(r'^-+|-+$'), '');
  const reserved = {'all', 'everyone', 'user', 'default', 'hermes'};
  final forms = <String>[];
  for (final form in [trimmed, collapsed.toString()]) {
    if (_validForm(form) && !reserved.contains(form) && !forms.contains(form)) {
      forms.add(form);
    }
  }
  return forms;
}

/// The tag autocomplete inserts: a friendly-name slug, else the handle.
String mentionTag(Agent agent, bool taken) {
  for (final value in [agent.title, agent.displayName]) {
    final forms = nameForms(value);
    if (forms.isNotEmpty) return forms.first;
  }
  return agentHandle(agent.name, taken).toLowerCase();
}

String _stripCode(String text) {
  final out = StringBuffer();
  var rest = text;
  while (true) {
    final start = rest.indexOf('```');
    if (start < 0) break;
    out.write(rest.substring(0, start));
    final end = rest.indexOf('```', start + 3);
    if (end < 0) {
      rest = rest.substring(start);
      break;
    }
    out.write(' ');
    rest = rest.substring(end + 3);
  }
  out.write(rest);
  final lines = out.toString().split('\n');
  final result = <String>[];
  for (final line in lines) {
    final parts = line.split('`');
    final piece = StringBuffer();
    var inside = false;
    for (var index = 0; index < parts.length; index++) {
      if (index > 0) inside = !inside;
      piece.write(inside ? ' ' : parts[index]);
    }
    // An unclosed backtick keeps the rest of the line as prose.
    result.add(inside ? line : piece.toString());
  }
  return result.join('\n');
}

/// The `@tokens` in prose, lowercased, in order.
List<String> mentionTokens(String text) {
  final prose = _stripCode(text).runes.map(String.fromCharCode).toList();
  final tokens = <String>[];
  for (var index = 0; index < prose.length; index++) {
    if (prose[index] != '@') continue;
    if (index > 0 && prose[index - 1].trim().isNotEmpty) continue;
    final token = StringBuffer();
    for (var next = index + 1; next < prose.length; next++) {
      final char = prose[next];
      if (char.length != 1 || !_tokenChar.hasMatch(char)) break;
      token.write(char);
    }
    final value = token.toString();
    if (value.isNotEmpty && _alnum.hasMatch(value[0])) {
      tokens.add(value.toLowerCase());
    }
  }
  return tokens;
}

/// The agents a message tags, skipping the one it is addressed to.
List<Agent> resolveMentions(String text, List<Agent> roster, String? active) {
  final taken = hermesTaken(roster);
  final byForm = <String, int?>{};
  for (var index = 0; index < roster.length; index++) {
    final agent = roster[index];
    if (agent.name == active) continue;
    final forms = <String>{
      agentHandle(agent.name, taken).toLowerCase(),
      agent.name.toLowerCase(),
      ...nameForms(agent.title),
      ...nameForms(agent.displayName),
    };
    for (final form in forms.where(_validForm)) {
      if (!byForm.containsKey(form)) {
        byForm[form] = index;
      } else if (byForm[form] != null && byForm[form] != index) {
        byForm[form] = null;
      }
    }
  }
  // Earlier names fill gaps only; a live name always wins.
  for (var index = 0; index < roster.length; index++) {
    final agent = roster[index];
    if (agent.name == active) continue;
    for (final name in agent.previousNames) {
      for (final form in nameForms(name)) {
        byForm.putIfAbsent(form, () => index);
      }
    }
  }
  final seen = <int>{};
  return [
    for (final token in mentionTokens(text))
      if (byForm[token] case final int index)
        if (seen.add(index)) roster[index],
  ];
}

const _notePrefix = '\n\n[@mentions resolved from the Bot Mode roster';

/// Text appended to a message that tags agents, so the agent receiving it
/// knows who each tag means and reaches them with its own `message_agent`.
String? mentionNote(List<Agent> mentioned, bool taken) {
  if (mentioned.isEmpty) return null;
  final lines = [
    for (final agent in mentioned)
      '@${agentHandle(agent.name, taken)} = agent profile "${agent.name}"'
          '${agent.enlisted || agent.displayName.isNotEmpty ? ' ("${agent.title}")' : ''}',
  ];
  return '$_notePrefix — the user is referring to: ${lines.join('; ')}. '
      'If they want one of these agents contacted, compose your own message '
      'and send it with your message_agent tool (agents on other connected '
      'machines are reachable too — the Desktop relays it); never forward the '
      'user’s text verbatim. If this session has no message_agent tool, '
      'agent messaging is unavailable here — say so.]';
}

/// The user's text without the mention note this client appended.
String? stripMentionNote(String raw) {
  final trimmed = raw.trimRight();
  final start = trimmed.lastIndexOf(_notePrefix);
  if (start < 0 || !trimmed.endsWith(']')) return null;
  if (trimmed.substring(start + 2).contains('\n\n')) return null;
  return raw.substring(0, start);
}

/// Profile names the gateway accepts for a new profile.
bool validProfileName(String value) {
  final name = value.trim();
  return name.isNotEmpty &&
      name.length <= 64 &&
      RegExp(r'^[a-z0-9][a-z0-9_-]*$').hasMatch(name) &&
      name != 'default';
}

/// A free profile name for a copy: `base-2`, `base-3`…
String? copyName(String source, Iterable<String> taken) {
  final used = taken.toSet();
  final base = source.length > 60 ? source.substring(0, 60) : source;
  for (var n = 2; n < 100; n++) {
    final name = '$base-$n';
    if (!used.contains(name) && validProfileName(name)) return name;
  }
  return null;
}

/// SOUL.md for a new agent: who it is.
String composeSoul(String name, String title, String description) {
  final shown = title.isEmpty ? name : title;
  return [
    '# $shown',
    '',
    if (title.isNotEmpty) '**Role:** $title',
    if (description.isNotEmpty) '**Mission:** $description',
    '',
    'You are $shown, a persistent named agent (profile `$name`) on this machine.',
    'You keep your own memory, skills, and conversation history across sessions.',
  ].join('\n');
}

// ── Group chats ───────────────────────────────────────────────────────

class RoomMember {
  const RoomMember({
    required this.memberId,
    required this.profile,
    required this.handle,
    this.displayName = '',
    this.wire = const {},
  });

  final String memberId;
  final String profile;
  final String handle;
  final String displayName;
  final Json wire;

  String get label => displayName.isEmpty ? '@$handle' : displayName;
}

class Room {
  const Room({
    required this.id,
    required this.name,
    this.members = const [],
    this.revision,
    this.latestSeq = 0,
    this.updatedAt = 0,
  });

  final String id;
  final String name;
  final List<RoomMember> members;
  final int? revision;
  final int latestSeq;
  final double updatedAt;

  static Room? fromWire(Json row) {
    final id = _string(row, 'room_id');
    if (id.isEmpty) return null;
    return Room(
      id: id,
      name: _string(row, 'name'),
      members: [
        for (final member in (row['members'] as List? ?? const []))
          if (member is Map)
            RoomMember(
              wire: Map<String, dynamic>.from(member),
              memberId: _string(member, 'member_id'),
              profile: _string(member, 'profile'),
              handle: _string(member, 'handle'),
              displayName: _string(member, 'display_name'),
            ),
      ],
      revision: _unsigned(row['revision']),
      latestSeq: _unsigned(row['latest_seq']) ?? 0,
      updatedAt: _number(row['updated_at']),
    );
  }

  RoomMember? member(String id) {
    for (final member in members) {
      if (member.memberId == id || member.profile == id) return member;
    }
    return null;
  }

  String? memberLabel(String id) => member(id)?.label;
}

/// A roster for `groups.create`: unique handles, none of them reserved.
List<Json> roomMembers(List<Agent> picked, bool taken) {
  final used = <String>{'all', 'everyone'};
  return [
    for (final agent in picked)
      () {
        final base = agentHandle(agent.name, taken).toLowerCase();
        var tag = base;
        var n = 2;
        while (!used.add(tag)) {
          tag = '$base$n';
          n++;
        }
        return <String, dynamic>{
          'member_id': agent.name,
          'profile': agent.name,
          'handle': tag,
          if (agent.title != agent.name) 'display_name': agent.title,
        };
      }(),
  ];
}

enum RoomLineKind { user, member, status, paused }

class RoomEvent {
  const RoomEvent({
    required this.seq,
    required this.kind,
    this.lineKind,
    this.text = '',
    this.member = '',
    this.actorName = '',
    this.eventId = '',
    this.thread = '',
    this.discussion = '',
    this.status = '',
    this.scheduled,
    this.round,
    this.payload = const {},
  });

  final int seq;
  final String kind;
  final RoomLineKind? lineKind;
  final String text;
  final String member;
  final String actorName;
  final String eventId;
  final String thread;

  /// The user message a member turn, cap or Continue belongs to.
  final String discussion;
  final String status;
  final String? scheduled;
  final int? round;
  final Json payload;

  static RoomEvent? fromWire(Json event) {
    final seq = _unsigned(event['seq']);
    if (seq == null) return null;
    final kind = _string(event, 'kind');
    final payload = event['payload'] is Map
        ? Map<String, dynamic>.from(event['payload'])
        : <String, dynamic>{};
    final actor = event['actor'];
    final actorId = _string(actor, 'id');
    String? scheduled;
    if (kind == 'message.user' &&
        _string(actor, 'kind') == 'user' &&
        (actorId.startsWith('cron:') || actorId.startsWith('cron-notice:'))) {
      final shown = _string(actor, 'display_name');
      scheduled = shown.isEmpty ? actorId : shown;
    }
    final memberId = _string(payload, 'member_id');
    final status = _string(payload, 'status');
    final lineKind = switch (kind) {
      'message.user' => RoomLineKind.user,
      'message.member' => RoomLineKind.member,
      'room.activity' when status == 'bounded' => RoomLineKind.paused,
      'turn.started' ||
      'turn.failed' ||
      'turn.cancelled' ||
      'member.unavailable' ||
      'room.created' ||
      'room.renamed' ||
      'room.members_changed' ||
      'room.stop_requested' ||
      'room.continued' ||
      'room.context_set' ||
      'room.routed' ||
      'room.assignment' => RoomLineKind.status,
      _ => null,
    };
    return RoomEvent(
      seq: seq,
      kind: kind,
      lineKind: lineKind,
      text: _string(payload, 'text'),
      member: memberId.isNotEmpty ? memberId : actorId,
      actorName: _string(actor, 'display_name'),
      eventId: _string(event, 'event_id'),
      thread: _string(payload, 'thread_id'),
      discussion: _string(payload, 'discussion_event_id'),
      status: status,
      scheduled: scheduled,
      round: _unsigned(payload['round_index']),
      payload: payload,
    );
  }

  /// Who said or did this, as the room names them.
  String who(Room? room) {
    final label = room?.memberLabel(member);
    if (label != null) return label;
    if (actorName.isNotEmpty) return actorName;
    return member;
  }

  /// The quiet status line shown in the log, translated.
  String? statusText(MobileStrings strings, Room? room) {
    String names(String key) => [
      for (final id in (payload[key] as List? ?? const []))
        if (id is String)
          if (room?.memberLabel(id) case final String label) label,
    ].join(strings.text('、'));
    final who = this.who(room);
    return switch (kind) {
      'turn.started' => strings.format('{name} 正在回复…', {'name': who}),
      'turn.failed' => strings.format('{name} 回复失败：{error}', {
        'name': who,
        'error': failureText(payload['error']),
      }),
      'turn.cancelled' => strings.format('{name} 的回复已停止', {'name': who}),
      'member.unavailable' => strings.format('{name} 暂时不可用', {'name': who}),
      'room.created' => strings.text('群聊已创建'),
      'room.renamed' => strings.format('群聊改名为「{name}」', {
        'name': _string(payload, 'name'),
      }),
      'room.members_changed' => strings.text('成员已更新'),
      'room.stop_requested' => strings.text('已请求停止'),
      'room.continued' => strings.text('已继续'),
      'room.context_set' => strings.text('群聊设置已更新'),
      'room.routed' =>
        payload['fallback'] == true
            ? strings.text('无法确定由谁回答，所以所有人都会回答')
            : payload['everyone'] == true || names('member_ids').isEmpty
            ? strings.text('已分配给所有人')
            : strings.format('已分配给 {names}', {'names': names('member_ids')}),
      'room.assignment' => () {
        final leadId = _string(payload, 'lead_member_id');
        final lead = room?.memberLabel(leadId) ?? leadId;
        final picked = names('member_ids');
        return payload['fallback'] == true || picked.isEmpty
            ? strings.format('{name} 亲自处理', {'name': lead})
            : strings.format('{name} 把这条交给了 {names}', {
                'name': lead,
                'names': picked,
              });
      }(),
      _ => null,
    };
  }
}

String failureText(Object? error) {
  if (error is String) return error;
  if (error is Map) {
    final message = error['message'] ?? error['code'];
    if (message is String) return message;
  }
  return '?';
}

/// Members whose turn has started and not yet ended, in the order they started.
List<String> replyingMembers(List<RoomEvent> events) {
  final live = <String>[];
  for (final event in events) {
    switch (event.kind) {
      case 'turn.started':
        if (!live.contains(event.member)) live.add(event.member);
      case 'turn.settled' ||
          'turn.failed' ||
          'turn.cancelled' ||
          'turn.deferred' ||
          'turn.reassigned' ||
          'member.unavailable':
        live.remove(event.member);
    }
  }
  return live;
}

class RoomPause {
  const RoomPause(this.count, this.actionable);
  final int count;
  final bool actionable;
}

/// A discussion paused at the gateway's cap: how much it said, and whether
/// Continue still means something. Follows the official desktop's
/// `pausedDiscussions` (MIT, © 2026 Nous Research).
Map<int, RoomPause> pausedDiscussions(
  List<RoomEvent> events,
  int maxContinues,
) {
  bool bounded(RoomEvent event) =>
      event.kind == 'room.activity' && event.status == 'bounded';
  final said = <String, int>{};
  final grants = <String, int>{};
  final counts = <int, int>{};
  for (final event in events) {
    final discussion = event.discussion;
    if (discussion.isEmpty) continue;
    if (event.kind == 'message.member') {
      said[discussion] = (said[discussion] ?? 0) + 1;
    } else if (event.kind == 'room.continued') {
      grants[discussion] = (grants[discussion] ?? 0) + 1;
    }
    if (bounded(event)) counts[event.seq] = said[discussion] ?? 0;
  }
  // Backward: a Stop retires every earlier pause, a Continue or later pause
  // its own discussion's, and a new user message its thread's.
  final moved = <int>{};
  final laterDiscussions = <String>{};
  final laterThreads = <String>{};
  var laterStop = false;
  for (final event in events.reversed) {
    if (bounded(event) &&
        (laterStop ||
            laterDiscussions.contains(event.discussion) ||
            (event.thread.isNotEmpty && laterThreads.contains(event.thread)))) {
      moved.add(event.seq);
    }
    if (event.kind == 'room.stop_requested') laterStop = true;
    if (event.discussion.isNotEmpty &&
        (event.kind == 'room.continued' || bounded(event))) {
      laterDiscussions.add(event.discussion);
    }
    if (event.kind == 'message.user' && event.thread.isNotEmpty) {
      laterThreads.add(event.thread);
    }
  }
  var lastStop = 0;
  final source = <String, int>{};
  final lastUserInThread = <String, int>{};
  for (final event in events) {
    if ((event.kind == 'room.stop_requested' ||
            event.kind == 'room.members_changed') &&
        event.seq > lastStop) {
      lastStop = event.seq;
    }
    if (event.kind == 'message.user') {
      if (event.eventId.isNotEmpty) source[event.eventId] = event.seq;
      if (event.thread.isNotEmpty) lastUserInThread[event.thread] = event.seq;
    }
  }
  return {
    for (final event in events.where(bounded))
      event.seq: () {
        final from = source[event.discussion] ?? event.seq;
        final fenced =
            lastStop > from ||
            (event.thread.isNotEmpty &&
                (lastUserInThread[event.thread] ?? 0) > from);
        return RoomPause(
          counts[event.seq] ?? 0,
          event.discussion.isNotEmpty &&
              !fenced &&
              !moved.contains(event.seq) &&
              (grants[event.discussion] ?? 0) < maxContinues,
        );
      }(),
  };
}

/// The room's purpose and what its driver is doing, from `groups.state`.
class RoomState {
  const RoomState({
    this.working = false,
    this.lastError,
    this.maxContinues = 5,
    this.pending = const [],
  });

  final bool working;
  final String? lastError;
  final int maxContinues;
  final List<Object?> pending;

  static RoomState fromWire(Json response) {
    final driver = response['driver_status'] is Map
        ? response['driver_status'] as Map
        : const {};
    final counts = driver['counts'] is Map ? driver['counts'] as Map : const {};
    final activity = driver['member_activity'];
    final error = driver['last_error'];
    return RoomState(
      working:
          driver['working'] == true ||
          (activity is List && activity.isNotEmpty) ||
          [
            'queued',
            'running',
            'stopping',
          ].any((key) => (_unsigned(counts[key]) ?? 0) > 0),
      lastError: error is String && error.isNotEmpty ? error : null,
      maxContinues: _unsigned(driver['max_continues']) ?? 5,
      pending: driver['pending_actions'] is List
          ? List<Object?>.from(driver['pending_actions'])
          : const [],
    );
  }

  bool get needsYou =>
      pending.any((action) => action is Map && action['kind'] == 'approval');

  bool get failed =>
      lastError != null ||
      pending.any((action) => action is Map && action['kind'] == 'retry');
}

/// What a sidebar row's dot says, most urgent first.
enum AgentActivity {
  needsYou(0xc68723, '需要你处理'),
  failed(0x9d3c32, '有成员失败'),
  working(0x2b5fd9, '工作中'),
  unread(0x179f8b, '有新消息');

  const AgentActivity(this.color, this.label);
  final int color;
  final String label;
}

/// The id the gateway gives a user post it logged (server namespace).
String loggedUserEventId(String clientEventId) =>
    'user:${sha256.convert(utf8.encode(clientEventId))}';

/// Agents offered by `@` completion: (tag to insert, who it is).
List<({String tag, String title})> agentCompletions(
  String word,
  List<Agent> roster,
  String? active,
) {
  if (!word.startsWith('@')) return const [];
  final typed = word.substring(1).toLowerCase();
  if (typed.contains(':')) return const [];
  final taken = hermesTaken(roster);
  return [
    for (final agent in roster)
      // An agent doesn't tag itself, and the pet's brain is no one to tag.
      if (agent.name != active &&
          !(agent.hidden && agent.name == petBrainProfile))
        if (mentionTag(agent, taken) case final tag
            when tag.startsWith(typed) ||
                agent.name.toLowerCase().startsWith(typed) ||
                agent.title.toLowerCase().contains(typed))
          (tag: '@$tag', title: agent.title),
  ].take(8).toList();
}

/// [text] as it goes out: the user's words plus, when they tag agents,
/// the note saying who each tag means.
String withMentionNote(String text, List<Agent> roster, String? active) {
  final note = mentionNote(
    resolveMentions(text, roster, active),
    hermesTaken(roster),
  );
  return note == null ? text : '$text$note';
}

/// Members offered by `@` completion in a group: `@all` then each member.
List<({String tag, String title})> roomCompletions(String word, Room room) {
  if (!word.startsWith('@')) return const [];
  final typed = word.substring(1).toLowerCase();
  return [
    if ('all'.startsWith(typed)) (tag: '@all', title: '所有人'),
    for (final member in room.members)
      if (member.handle.toLowerCase().startsWith(typed) ||
          member.displayName.toLowerCase().contains(typed))
        (tag: '@${member.handle}', title: member.label),
  ];
}
