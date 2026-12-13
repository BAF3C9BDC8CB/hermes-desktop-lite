import 'package:flutter/widgets.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:hermes_mobile/agents.dart';
import 'package:hermes_mobile/message_content.dart';
import 'package:hermes_mobile/mobile_locale.dart';

Agent agent(String name, {String title = '', Map<String, dynamic>? meta}) =>
    Agent.fromWire({
      'name': name,
      if (title.isNotEmpty) 'display_name': title,
      'ui_meta': ?(meta == null ? null : {agentMetaKey: meta}),
    }, 0)!;

RoomEvent event(int seq, String kind, Map<String, dynamic> payload) =>
    RoomEvent.fromWire({
      'seq': seq,
      'kind': kind,
      'event_id': payload['event_id'] ?? 'e$seq',
      'actor': {'kind': 'user', 'id': 'u'},
      'payload': payload,
    })!;

void main() {
  test('profiles read as agents with the desktop meta block', () {
    final now = 1000.0;
    final row = {
      'name': 'ops',
      'description': 'old',
      'ui_meta': {
        agentMetaKey: {'title': 'Ops Lead', 'color': '#3e8e83', 'x': 1},
      },
      'ui_meta_revisions': {agentMetaKey: 4},
      'canonical_session': {
        'id': 'chat-1',
        'resolved_id': 'tip-1',
        'preview': 'hi',
        'last_active': 990,
      },
      'worker_session': {'last_active': 950},
      'previous_names': ['operator'],
    };
    final ops = Agent.fromWire(row, now)!;
    expect(ops.title, 'Ops Lead');
    expect(ops.description, 'old');
    expect(ops.color, 0x3e8e83);
    expect(ops.enlisted, isTrue);
    expect(ops.working, isTrue);
    expect(ops.isChat('tip-1'), isTrue);
    expect(ops.initial, 'O');
    final patch = ops.metaPatch({'title': 'Ops', 'color': null}, nowMs: 7);
    expect(patch['ui_meta'][agentMetaKey], {
      'title': 'Ops',
      'x': 1,
      'created': 7,
    });
    expect(patch['ui_meta_expected_revisions'], {agentMetaKey: 4});

    final hermes = Agent.fromWire({'name': 'default', 'is_default': true}, 0)!;
    expect(hermes.title, 'Hermes');
    expect(Agent.fromWire({'name': petBrainProfile}, 0)!.hidden, isTrue);
    expect(
      Agent.fromWire({
        'name': petBrainProfile,
        'ui_meta': {
          agentMetaKey: {'hidden': false},
        },
      }, 0)!.hidden,
      isFalse,
    );
    // Same swatch rule as the desktop: 31-hash of the profile name.
    expect(agentColors.contains(agent('writer').swatch), isTrue);
  });

  test('mentions resolve by handle, slug and earlier name', () {
    final roster = [
      agent('default'),
      agent('ops', meta: {'title': 'Ops Lead'}),
      agent('writer', title: 'Writer Bot'),
      Agent(name: 'research', title: 'Research', previousNames: ['scout']),
    ];
    final found = resolveMentions(
      '@hermes ask @ops-lead and @writerbot, `@research` @scout x@ops',
      roster,
      null,
    ).map((a) => a.name);
    expect(found, ['default', 'ops', 'writer', 'research']);
    expect(resolveMentions('@ops', roster, 'ops'), isEmpty);
    expect(nameForms('Ops Lead!'), ['ops-lead', 'opslead']);
    expect(nameForms('研究员'), isEmpty);
    expect(mentionTag(roster[1], false), 'ops-lead');
    expect(mentionTag(roster[0], false), 'hermes');

    final sent = withMentionNote('hi @ops-lead', roster, null);
    expect(sent, startsWith('hi @ops-lead\n\n[@mentions resolved'));
    expect(sent, contains('@ops = agent profile "ops" ("Ops Lead")'));
    expect(stripMentionNote(sent), 'hi @ops-lead');
    expect(projectUserMessage(sent).body, 'hi @ops-lead');
    expect(withMentionNote('plain', roster, null), 'plain');

    final offered = agentCompletions('@w', roster, 'ops');
    expect(offered.map((row) => row.tag), ['@writer-bot']);
    expect(agentCompletions('@file:', roster, null), isEmpty);
  });

  test('new agents and copies get valid names and a persona', () {
    expect(validProfileName('ops-2'), isTrue);
    expect(validProfileName('Ops'), isFalse);
    expect(validProfileName('default'), isFalse);
    expect(validProfileName('-x'), isFalse);
    expect(copyName('ops', ['ops', 'ops-2']), 'ops-3');
    final soul = composeSoul('ops', 'Ops Lead', 'Keeps things running');
    expect(soul, startsWith('# Ops Lead\n\n**Role:** Ops Lead\n'));
    expect(soul, contains('(profile `ops`)'));
  });

  test('room members get unique handles that are never reserved', () {
    final members = roomMembers([
      agent('default'),
      agent('all'),
      agent('ops', meta: {'title': 'Ops'}),
    ], false);
    expect(members.map((m) => m['handle']), ['hermes', 'all2', 'ops']);
    expect(members[2]['display_name'], 'Ops');
    expect(members[0].containsKey('display_name'), isFalse);
  });

  test('room log status lines, replies in progress and pauses', () {
    final room = Room.fromWire({
      'room_id': 'r',
      'name': 'Team',
      'members': [
        {
          'member_id': 'a',
          'profile': 'a',
          'handle': 'a',
          'display_name': 'Ann',
        },
        {'member_id': 'b', 'profile': 'b', 'handle': 'b'},
      ],
    })!;
    const zh = MobileStrings(Locale('zh'));
    const en = MobileStrings(Locale('en'));
    final started = event(2, 'turn.started', {'member_id': 'a'});
    expect(started.statusText(zh, room), 'Ann 正在回复…');
    expect(started.statusText(en, room), 'Ann is replying…');
    expect(
      event(3, 'room.routed', {
        'member_ids': ['b'],
      }).statusText(zh, room),
      '已分配给 @b',
    );
    expect(
      event(4, 'turn.failed', {
        'member_id': 'b',
        'error': {'message': 'boom'},
      }).statusText(zh, room),
      '@b 回复失败：boom',
    );

    final log = [
      event(1, 'message.user', {
        'event_id': 'd1',
        'thread_id': 'd1',
        'text': 'go',
      }),
      started,
      event(5, 'message.member', {
        'member_id': 'a',
        'discussion_event_id': 'd1',
        'thread_id': 'd1',
        'text': 'x',
      }),
      event(6, 'room.activity', {
        'status': 'bounded',
        'discussion_event_id': 'd1',
        'thread_id': 'd1',
      }),
    ];
    expect(replyingMembers(log), ['a']);
    expect(log.last.lineKind, RoomLineKind.paused);
    final pause = pausedDiscussions(log, 5)[6]!;
    expect(pause.count, 1);
    expect(pause.actionable, isTrue);
    final stopped = [...log, event(7, 'room.stop_requested', {})];
    expect(pausedDiscussions(stopped, 5)[6]!.actionable, isFalse);
    expect(
      pausedDiscussions([
        ...log,
        event(7, 'room.continued', {'discussion_event_id': 'd1'}),
      ], 1)[6]!.actionable,
      isFalse,
    );
    expect(roomCompletions('@', room).map((r) => r.tag), ['@all', '@a', '@b']);
    expect(loggedUserEventId('abc'), startsWith('user:ba7816bf'));
  });
}
