import 'dart:async';
import 'dart:convert';

import 'package:flutter/foundation.dart';
import 'package:flutter_secure_storage/flutter_secure_storage.dart';
import 'package:uuid/uuid.dart';

import 'agents.dart';
import 'cron_page.dart' show cronJobsPath, cronJobTitle, cronScheduleText;
import 'gateway.dart';

/// One room's log as this client has read it.
class RoomFeed {
  final List<RoomEvent> events = [];
  int cursor = 0;
  bool loading = false;
  bool again = false;
  String? error;

  /// Posts sent but not yet in the log, by client event id.
  final Map<String, String> pending = {};
}

class AgentRoutine {
  const AgentRoutine(this.title, this.schedule, this.enabled);
  final String title;
  final String schedule;
  final bool enabled;
}

/// A routine's own name, without the classic `[bot:<name>]` prefix.
String routineTitle(String name) {
  final trimmed = name.trim();
  if (trimmed.startsWith('[bot:')) {
    final end = trimmed.indexOf(']');
    if (end > 0) return trimmed.substring(end + 1).trim();
  }
  return trimmed;
}

/// Agents (gateway profiles) and group chats for one gateway, shared by the
/// sidebar, Bot Chat and the room pages.
class AgentRoster extends ChangeNotifier {
  AgentRoster._(this.gateway)
    : _seenKey =
          'hermes.mobile.agent-seen.v1.${base64Url.encode(utf8.encode(gateway.base.toString()))}' {
    _events = gateway.events.listen(_onEvent);
    unawaited(_restoreSeen());
  }

  static final _instances = Expando<AgentRoster>();
  static const _vault = FlutterSecureStorage();

  static AgentRoster forGateway(Gateway gateway) =>
      _instances[gateway] ??= AgentRoster._(gateway);

  final Gateway gateway;
  final String _seenKey;
  late final StreamSubscription<Json> _events;

  List<Agent> agents = const [];
  List<Room> rooms = const [];
  final Map<String, RoomState> states = {};
  final Map<String, RoomFeed> feeds = {};
  final Map<String, Uint8List?> avatars = {};
  final Set<String> opening = {};

  /// Agent name → Bot Chat `last_active` read; room id → latest seq read.
  final Map<String, double> agentSeen = {};
  final Map<String, int> roomSeen = {};

  bool loaded = false;
  bool loading = false;
  String? error;

  /// `groups.*` support: null until asked.
  bool? groupsCapable;
  List<String> seatable = const [];

  /// The open Bot Chat or room, which never shows as unread.
  String? activeAgent;
  String? activeRoom;

  int _watchers = 0;
  Timer? _poll;
  int _capabilityConnection = -1;
  Future<void>? _refreshing;

  bool get taken => hermesTaken(agents);

  List<Agent> get visible => [
    for (final agent in agents)
      if (!agent.hidden) agent,
  ];

  List<Agent> get hiddenAgents => [
    for (final agent in agents)
      if (agent.hidden) agent,
  ];

  Agent? agent(String name) {
    for (final agent in agents) {
      if (agent.name == name) return agent;
    }
    return null;
  }

  Room? room(String id) {
    for (final room in rooms) {
      if (room.id == id) return room;
    }
    return null;
  }

  /// The agent whose Bot Chat has this session id.
  Agent? chatOwner(String profile, String? session) {
    if (session == null) return null;
    final owner = agent(profile);
    return owner != null && owner.isChat(session) ? owner : null;
  }

  /// Start polling while something shows agents; [unwatch] stops it.
  void watch() {
    _watchers++;
    if (_watchers == 1) {
      unawaited(refresh());
      _poll = Timer.periodic(const Duration(seconds: 15), (_) {
        unawaited(refresh());
      });
    }
  }

  void unwatch() {
    _watchers = _watchers > 0 ? _watchers - 1 : 0;
    if (_watchers == 0) {
      _poll?.cancel();
      _poll = null;
    }
  }

  void _onEvent(Json event) {
    final type = event['type'];
    if (type == 'groups.changed') {
      final payload = event['payload'];
      final ids = payload is Map && payload['room_ids'] is List
          ? (payload['room_ids'] as List).whereType<String>().toSet()
          : null;
      unawaited(_refreshRooms(ids));
      return;
    }
    if (type == 'client.connection' &&
        event['payload'] is Map &&
        (event['payload'] as Map)['state'] == 'online' &&
        _watchers > 0) {
      unawaited(refresh());
    }
  }

  Future<void> refresh() {
    return _refreshing ??= _refresh().whenComplete(() => _refreshing = null);
  }

  Future<void> _refresh() async {
    if (gateway.link != GatewayLink.online) return;
    loading = true;
    notifyListeners();
    try {
      final listed = await gateway.call('profiles.list', {
        'include_sessions': true,
      });
      final now = DateTime.now().millisecondsSinceEpoch / 1000;
      agents = [
        for (final row in (listed['profiles'] as List? ?? const []))
          if (row is Json)
            if (Agent.fromWire(row, now) case final Agent agent) agent,
      ];
      _seedAgentSeen();
      error = null;
      loaded = true;
      unawaited(_loadAvatars());
      await _refreshRooms(null);
    } on GatewayError catch (e) {
      error = e.message;
    } catch (e) {
      error = '$e';
    } finally {
      loading = false;
      notifyListeners();
    }
  }

  Future<void> _refreshRooms(Set<String>? only) async {
    if (gateway.link != GatewayLink.online) return;
    // Seatable profiles change as agents come and go, so a full refresh
    // reads them again; event-driven room refreshes reuse the last answer.
    if (only == null || _capabilityConnection != gateway.connectionRevision) {
      try {
        final caps = await gateway.call('groups.capabilities', {});
        final methods = (caps['methods'] as List? ?? const [])
            .whereType<String>()
            .toSet();
        groupsCapable = const [
          'groups.list',
          'groups.create',
          'groups.send',
          'groups.log',
        ].every((m) => methods.isEmpty || methods.contains(m));
        seatable = (caps['seatable_profiles'] as List? ?? const [])
            .whereType<String>()
            .toList();
      } on GatewayError {
        groupsCapable = false;
      } catch (_) {
        return;
      }
      _capabilityConnection = gateway.connectionRevision;
    }
    if (groupsCapable != true) {
      rooms = const [];
      notifyListeners();
      return;
    }
    try {
      final listed = await gateway.call('groups.list', {'limit': 100});
      rooms = [
        for (final row in (listed['rooms'] as List? ?? const []))
          if (row is Json)
            if (Room.fromWire(row) case final Room room) room,
      ]..sort((a, b) => b.updatedAt.compareTo(a.updatedAt));
      _seedRoomSeen();
      final ids = {for (final room in rooms) room.id};
      states.removeWhere((id, _) => !ids.contains(id));
      feeds.removeWhere((id, _) => !ids.contains(id));
      notifyListeners();
      await Future.wait([
        for (final room in rooms)
          if (only == null || only.contains(room.id)) ...[
            loadState(room.id),
            if (feeds.containsKey(room.id)) loadLog(room.id),
          ],
      ]);
    } on GatewayError catch (e) {
      error = e.message;
      notifyListeners();
    } catch (_) {}
  }

  Future<void> loadState(String id) async {
    try {
      final response = await gateway.call('groups.state', {'room_id': id});
      states[id] = RoomState.fromWire(response);
      notifyListeners();
    } catch (_) {}
  }

  RoomFeed feed(String id) => feeds.putIfAbsent(id, RoomFeed.new);

  Future<void> loadLog(String id) async {
    final feed = this.feed(id);
    if (feed.loading) {
      feed.again = true;
      return;
    }
    feed.loading = true;
    notifyListeners();
    try {
      while (true) {
        final response = await gateway.call('groups.log', {
          'room_id': id,
          'since_seq': feed.cursor,
          'limit': roomLogPage,
        });
        final events = [
          for (final row in (response['events'] as List? ?? const []))
            if (row is Json)
              if (RoomEvent.fromWire(row) case final RoomEvent event) event,
        ];
        for (final event in events) {
          if (event.seq > feed.cursor) {
            feed.events.add(event);
            feed.cursor = event.seq;
          }
        }
        feed.pending.removeWhere(
          (key, _) => feed.events.any(
            (event) =>
                event.kind == 'message.user' &&
                event.eventId == loggedUserEventId(key),
          ),
        );
        feed.error = null;
        if (events.length < roomLogPage && !feed.again) break;
        feed.again = false;
      }
      if (activeRoom == id) markRoomSeen(id);
    } on GatewayError catch (e) {
      feed.error = e.message;
    } catch (e) {
      feed.error = '$e';
    } finally {
      feed.loading = false;
      notifyListeners();
    }
  }

  Future<void> _loadAvatars() async {
    for (final agent in agents) {
      if (!agent.hasAvatar) {
        avatars.remove(agent.name);
        continue;
      }
      if (avatars.containsKey(agent.name)) continue;
      avatars[agent.name] = null;
      try {
        final response = await gateway.call('profiles.get_asset', {
          'name': agent.name,
          'asset': 'avatar',
        });
        final data = response['data'];
        if (response['found'] == true && data is String) {
          final comma = data.indexOf(',');
          avatars[agent.name] = base64Decode(data.substring(comma + 1));
          notifyListeners();
        }
      } catch (_) {
        avatars.remove(agent.name);
      }
    }
  }

  // ── Bot Chat ──────────────────────────────────────────────────────

  /// The Bot Chat's stored session id, creating the chat when the agent
  /// has none yet.
  Future<String> botChat(String name) async {
    final existing = agent(name)?.chat;
    if (existing != null) return existing;
    opening.add(name);
    notifyListeners();
    try {
      final response = await gateway.openSession(
        name,
        null,
        launch: {
          'title': botChatTitle,
          'hidden': true,
          'follow_profile_config': true,
        },
      );
      final runtime = response['session_id'];
      final stored = response['stored_session_id'];
      if (runtime is! String ||
          runtime.isEmpty ||
          stored is! String ||
          stored.isEmpty) {
        throw GatewayError('网关没有返回新会话');
      }
      // The session authority resolves-or-creates a titled chat in one
      // step; the older route titles it lazily, so claim the name now.
      if (!gateway.canonical) {
        try {
          await gateway.call('session.title', {
            'session_id': runtime,
            'title': botChatTitle,
          });
        } on GatewayError catch (e) {
          if (!e.message.toLowerCase().contains('already in use')) rethrow;
          // Another writer claimed the name first: adopt theirs.
          await refresh();
          final adopted = agent(name)?.chat;
          if (adopted != null) return adopted;
          rethrow;
        }
      }
      unawaited(refresh());
      return stored;
    } finally {
      opening.remove(name);
      notifyListeners();
    }
  }

  // ── Editing agents ────────────────────────────────────────────────

  Future<void> configure(Agent agent, Map<String, Object?> fields) async {
    await gateway.call('profiles.configure', agent.metaPatch(fields));
    await refresh();
  }

  Future<void> setHidden(Agent agent, bool hidden) =>
      configure(agent, {'hidden': hidden});

  /// Creates profile [name] as an agent; returns its name.
  Future<String> create({
    required String name,
    required String title,
    required String description,
    int? color,
    bool cloneDefault = true,
    Uint8List? avatar,
  }) async {
    final shown = title == name ? '' : title;
    await gateway.call('profiles.create', {
      'name': name,
      'description': description,
      if (cloneDefault) 'clone_from': 'default',
      'soul': composeSoul(name, shown, description),
    }, timeout: const Duration(seconds: 90));
    await gateway.call('profiles.configure', {
      'name': name,
      'ui_meta': {
        agentMetaKey: {
          'title': title.isEmpty ? name : title,
          if (description.isNotEmpty) 'description': description,
          'color': ?(color == null ? null : agentColorText(color)),
          'created': DateTime.now().millisecondsSinceEpoch,
        },
      },
    });
    if (avatar != null) await setAvatar(name, avatar);
    await refresh();
    return name;
  }

  Future<void> setAvatar(String name, Uint8List? png) async {
    await gateway.call('profiles.set_asset', {
      'name': name,
      'asset': 'avatar',
      if (png == null)
        'clear': true
      else
        'data': 'data:image/png;base64,${base64Encode(png)}',
    });
    if (png == null) {
      avatars.remove(name);
    } else {
      avatars[name] = png;
    }
    notifyListeners();
  }

  /// A copy of [source] under a free name, with its look and persona.
  Future<String> duplicate(Agent source) async {
    final name = copyName(source.name, agents.map((agent) => agent.name));
    if (name == null) throw GatewayError('没有可用的配置档案名');
    Uint8List? avatar;
    if (source.hasAvatar) {
      try {
        final response = await gateway.call('profiles.get_asset', {
          'name': source.name,
          'asset': 'avatar',
        });
        final data = response['data'];
        if (response['found'] == true && data is String) {
          avatar = base64Decode(data.substring(data.indexOf(',') + 1));
        }
      } catch (_) {}
    }
    await gateway.call('profiles.create', {
      'name': name,
      'description': source.description,
      'clone_from': source.name,
      'clone_channels': false,
    }, timeout: const Duration(seconds: 90));
    final meta = Map<String, dynamic>.from(source.meta)
      ..removeWhere(
        (key, _) => const {
          'chat',
          'created',
          'image',
          'groups',
          'group',
          'hidden',
          'color',
        }.contains(key),
      );
    meta['title'] = '${source.title}（副本）';
    if (source.color case final int color) {
      meta['color'] = agentColorText(color);
    }
    meta['created'] = DateTime.now().millisecondsSinceEpoch;
    await gateway.call('profiles.configure', {
      'name': name,
      'ui_meta': {agentMetaKey: meta},
    });
    if (avatar != null) {
      try {
        await setAvatar(name, avatar);
      } catch (_) {}
    }
    await refresh();
    return name;
  }

  Future<List<AgentRoutine>> routines(String name) async {
    final rows = await gateway.apiRows(cronJobsPath, query: {'profile': name});
    return [
      for (final row in rows)
        if (row['profile'] == null ||
            row['profile'] == '' ||
            row['profile'] == name)
          AgentRoutine(
            routineTitle(cronJobTitle(row, '')),
            cronScheduleText(row),
            row['enabled'] != false && row['state'] != 'paused',
          ),
    ];
  }

  // ── Groups ────────────────────────────────────────────────────────

  Future<String> createRoom(String name, List<Agent> picked) async {
    final id = 'room-${_eventId()}';
    final response = await gateway.call('groups.create', {
      'room_id': id,
      'name': name,
      'members': roomMembers(picked, taken),
    });
    final created = response['room'] is Json
        ? Room.fromWire(response['room'] as Json)
        : null;
    if (created != null && room(created.id) == null) {
      rooms = [created, ...rooms];
      notifyListeners();
    }
    unawaited(_refreshRooms(null));
    return created?.id ?? id;
  }

  /// Sends [text] to a room; true once the gateway took it.
  Future<void> send(String id, String text, {String thread = ''}) async {
    final eventId = _eventId();
    final feed = this.feed(id);
    feed.pending[eventId] = text;
    notifyListeners();
    try {
      final receipt = await gateway.call('groups.send', {
        'room_id': id,
        'event_id': eventId,
        'payload': {
          'text': text,
          'thread_id': thread.isEmpty ? eventId : thread,
        },
      });
      if (receipt['client_event_id'] != eventId ||
          receipt['accepted'] == false) {
        throw GatewayError('网关没有收下这条消息');
      }
      unawaited(loadLog(id));
      unawaited(loadState(id));
    } on GatewayError catch (e) {
      final data = e.data;
      if (data == null || data['admitted'] == false) {
        feed.pending.remove(eventId);
      }
      notifyListeners();
      rethrow;
    }
  }

  Future<void> stop(String id) async {
    await gateway.call('groups.stop', {'room_id': id, 'cancel_id': _eventId()});
    unawaited(loadLog(id));
    unawaited(loadState(id));
  }

  Future<void> resume(String id, String discussion) async {
    await gateway.call('groups.continue', {
      'room_id': id,
      'discussion_event_id': discussion,
    });
    unawaited(loadLog(id));
    unawaited(loadState(id));
  }

  Future<void> rename(String id, String name) async {
    await gateway.call('groups.rename', {
      'room_id': id,
      'event_id': _eventId(),
      'name': name,
    });
    await _refreshRooms({id});
  }

  bool canSeat(String name) => seatable.contains(name);

  /// Rows the member editor offers: the room's own records, then every
  /// seatable agent not in it yet.
  List<Json> memberCandidates(Room room) {
    final additions = [
      for (final agent in agents)
        // Same rule as @ completion: the hidden pet brain is no member.
        if (canSeat(agent.name) &&
            !(agent.hidden && agent.name == petBrainProfile) &&
            !room.members.any(
              (m) =>
                  m.memberId.toLowerCase() == agent.name.toLowerCase() ||
                  (_peer(m.wire) == false && m.profile == agent.name),
            ))
          agent,
    ];
    return [
      for (final member in room.members) member.wire,
      for (final row in roomMembers(additions, taken))
        if (!room.members.any(
          (m) => m.handle.toLowerCase() == '${row['handle']}'.toLowerCase(),
        ))
          row,
    ];
  }

  static bool _peer(Json wire) {
    final target = wire['target'];
    return target is Map && target['kind'] == 'peer';
  }

  /// Members that live on another machine; the editor keeps them.
  static bool lockedMember(RoomMember member) => _peer(member.wire);

  Future<void> updateMembers(Room room, List<Json> members) async {
    final revision = room.revision;
    if (revision == null) throw GatewayError('网关不支持修改成员');
    try {
      await gateway.call('groups.members.update', {
        'room_id': room.id,
        'event_id': _eventId(),
        'expected_revision': revision,
        'members': members,
      });
    } on GatewayError catch (e) {
      if (e.data?['reason'] == 'room_membership_busy') {
        throw GatewayError('请等群聊空闲后再修改成员');
      }
      rethrow;
    }
    await _refreshRooms({room.id});
  }

  Future<void> disband(String id) async {
    await gateway.call('groups.disband', {'room_id': id});
    rooms = [
      for (final room in rooms)
        if (room.id != id) room,
    ];
    states.remove(id);
    feeds.remove(id);
    roomSeen.remove(id);
    notifyListeners();
    unawaited(_saveSeen());
  }

  // ── Activity ──────────────────────────────────────────────────────

  AgentActivity? agentActivity(Agent agent) {
    if (agent.working || opening.contains(agent.name)) {
      return AgentActivity.working;
    }
    final seen = agentSeen[agent.name] ?? agent.lastActive;
    return activeAgent != agent.name && agent.lastActive > seen + 0.5
        ? AgentActivity.unread
        : null;
  }

  AgentActivity? roomActivity(Room room) {
    final state = states[room.id];
    if (state?.needsYou == true) return AgentActivity.needsYou;
    if (state?.failed == true) return AgentActivity.failed;
    final feed = feeds[room.id];
    if (state?.working == true ||
        (feed != null && replyingMembers(feed.events).isNotEmpty)) {
      return AgentActivity.working;
    }
    final seen = roomSeen[room.id] ?? room.latestSeq;
    return activeRoom != room.id && room.latestSeq > seen
        ? AgentActivity.unread
        : null;
  }

  void markAgentSeen(String name) {
    final active = agent(name)?.lastActive ?? 0;
    if ((agentSeen[name] ?? -1) < active) {
      agentSeen[name] = active;
      unawaited(_saveSeen());
      notifyListeners();
    }
  }

  void markRoomSeen(String id) {
    final latest = [
      room(id)?.latestSeq ?? 0,
      feeds[id]?.cursor ?? 0,
    ].reduce((a, b) => a > b ? a : b);
    if ((roomSeen[id] ?? -1) < latest) {
      roomSeen[id] = latest;
      unawaited(_saveSeen());
      notifyListeners();
    }
  }

  void _seedAgentSeen() {
    var changed = false;
    for (final agent in agents) {
      if (!agentSeen.containsKey(agent.name)) {
        agentSeen[agent.name] = agent.lastActive;
        changed = true;
      }
    }
    if (activeAgent case final String name) {
      final active = agent(name)?.lastActive ?? 0;
      if ((agentSeen[name] ?? 0) < active) {
        agentSeen[name] = active;
        changed = true;
      }
    }
    if (changed) unawaited(_saveSeen());
  }

  void _seedRoomSeen() {
    var changed = false;
    for (final room in rooms) {
      if (!roomSeen.containsKey(room.id) || activeRoom == room.id) {
        if (roomSeen[room.id] != room.latestSeq) changed = true;
        roomSeen[room.id] = room.latestSeq;
      }
    }
    if (changed) unawaited(_saveSeen());
  }

  bool _restored = false;

  Future<void> _restoreSeen() async {
    try {
      final raw = await _vault.read(key: _seenKey);
      if (raw != null) {
        final decoded = jsonDecode(raw);
        if (decoded is Map) {
          final agents = decoded['agents'];
          final rooms = decoded['rooms'];
          if (agents is Map) {
            agents.forEach((key, value) {
              if (key is String && value is num) {
                agentSeen.putIfAbsent(key, () => value.toDouble());
              }
            });
          }
          if (rooms is Map) {
            rooms.forEach((key, value) {
              if (key is String && value is int) {
                roomSeen.putIfAbsent(key, () => value);
              }
            });
          }
        }
      }
    } catch (_) {
      // Tests and first runs have no stored markers.
    }
    _restored = true;
    notifyListeners();
  }

  Future<void> _saveSeen() async {
    if (!_restored) return;
    try {
      await _vault.write(
        key: _seenKey,
        value: jsonEncode({'agents': agentSeen, 'rooms': roomSeen}),
      );
    } catch (_) {}
  }

  static String _eventId() => const Uuid().v4().replaceAll('-', '');

  @override
  void dispose() {
    _poll?.cancel();
    unawaited(_events.cancel());
    super.dispose();
  }
}
