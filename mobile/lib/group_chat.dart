import 'dart:async';

import 'package:material_ui/material_ui.dart';

import 'agent_roster.dart';
import 'agents.dart';
import 'agents_view.dart';
import 'gateway.dart';
import 'mobile_locale.dart';
import 'ui_kit.dart';

/// One gateway group chat: the log, a composer with `@member` completion,
/// Stop and Continue, and the room's own menu.
class GroupChatPage extends StatefulWidget {
  const GroupChatPage({super.key, required this.roster, required this.roomId});

  final AgentRoster roster;
  final String roomId;

  @override
  State<GroupChatPage> createState() => _GroupChatPageState();
}

enum _RoomAction { rename, members, disband }

class _GroupChatPageState extends State<GroupChatPage> {
  final draft = TextEditingController();
  final focus = FocusNode();
  final scroll = ScrollController();
  Timer? poll;
  bool sending = false;
  bool acting = false;
  int shownSeq = 0;

  AgentRoster get roster => widget.roster;

  @override
  void initState() {
    super.initState();
    roster.watch();
    roster.activeRoom = widget.roomId;
    unawaited(roster.loadLog(widget.roomId));
    unawaited(roster.loadState(widget.roomId));
    // The roster polls every 15s; an open room reads its log more often.
    poll = Timer.periodic(const Duration(seconds: 5), (_) {
      final state = roster.states[widget.roomId];
      final feed = roster.feeds[widget.roomId];
      if (state?.working == true ||
          (feed != null &&
              (feed.pending.isNotEmpty ||
                  replyingMembers(feed.events).isNotEmpty))) {
        unawaited(roster.loadLog(widget.roomId));
        unawaited(roster.loadState(widget.roomId));
      }
    });
    draft.addListener(() => setState(() {}));
    roster.addListener(_follow);
  }

  @override
  void dispose() {
    poll?.cancel();
    roster.removeListener(_follow);
    if (roster.activeRoom == widget.roomId) {
      roster.markRoomSeen(widget.roomId);
      roster.activeRoom = null;
    }
    roster.unwatch();
    draft.dispose();
    focus.dispose();
    scroll.dispose();
    super.dispose();
  }

  /// Keep the newest line in view as the log grows.
  void _follow() {
    final cursor = roster.feeds[widget.roomId]?.cursor ?? 0;
    if (cursor == shownSeq) return;
    shownSeq = cursor;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (scroll.hasClients) {
        scroll.animateTo(
          0,
          duration: const Duration(milliseconds: 220),
          curve: Curves.easeOut,
        );
      }
    });
  }

  void flash(String text) =>
      ScaffoldMessenger.maybeOf(context)
          ?.showSnackBar(SnackBar(content: Text(context.tr(text))));

  Future<void> act(Future<void> Function() action) async {
    setState(() => acting = true);
    try {
      await action();
    } catch (e) {
      if (mounted) flash(e is GatewayError ? e.message : '$e');
    } finally {
      if (mounted) setState(() => acting = false);
    }
  }

  Future<void> send() async {
    final text = draft.text.trim();
    if (text.isEmpty || sending) return;
    setState(() => sending = true);
    try {
      await roster.send(widget.roomId, text);
      draft.clear();
    } catch (e) {
      if (mounted) flash(e is GatewayError ? e.message : '$e');
    } finally {
      if (mounted) setState(() => sending = false);
    }
  }

  /// The `@word` before the cursor, when it can still name a member.
  ({int start, int end, String word})? mentionToken() {
    final value = draft.value;
    if (!value.selection.isValid || !value.selection.isCollapsed) return null;
    final cursor = value.selection.extentOffset;
    final text = value.text;
    final before = text.substring(0, cursor);
    final start = before.lastIndexOf('@');
    if (start < 0) return null;
    if (start > 0 && !RegExp(r'[\s(\[（【]').hasMatch(text[start - 1])) {
      return null;
    }
    final word = before.substring(start);
    if (!RegExp(r'^@[\p{L}\p{N}_.-]*$', unicode: true).hasMatch(word)) {
      return null;
    }
    return (start: start, end: cursor, word: word);
  }

  void insertMention(String tag) {
    final token = mentionToken();
    if (token == null) return;
    final value = draft.value;
    final replacement = '$tag ';
    draft.value = value
        .replaced(TextRange(start: token.start, end: token.end), replacement)
        .copyWith(
          selection: TextSelection.collapsed(
            offset: token.start + replacement.length,
          ),
          composing: TextRange.empty,
        );
    focus.requestFocus();
  }

  Future<void> rename(Room room) async {
    final field = TextEditingController(text: room.name);
    final name = await showDialog<String>(
      context: context,
      builder: (dialog) => AlertDialog(
        title: Text(context.tr('群聊改名')),
        content: TextField(
          controller: field,
          autofocus: true,
          decoration: InputDecoration(hintText: context.tr('群聊名称')),
          onSubmitted: (value) => Navigator.pop(dialog, value.trim()),
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(dialog),
            child: Text(context.tr('取消')),
          ),
          FilledButton(
            onPressed: () => Navigator.pop(dialog, field.text.trim()),
            child: Text(context.tr('保存')),
          ),
        ],
      ),
    );
    field.dispose();
    if (name == null || name.isEmpty || name == room.name) return;
    await act(() => roster.rename(room.id, name));
  }

  Future<void> disband(Room room) async {
    final confirmed = await showDialog<bool>(
      context: context,
      builder: (dialog) => AlertDialog(
        title: Text(context.tr('解散群聊？')),
        content: Text(context.tr('群聊和它的记录会从网关删除，成员智能体本身不受影响。这一步不能撤销。')),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(dialog, false),
            child: Text(context.tr('取消')),
          ),
          FilledButton(
            style: FilledButton.styleFrom(
              backgroundColor: Theme.of(dialog).colorScheme.error,
              foregroundColor: Theme.of(dialog).colorScheme.onError,
            ),
            onPressed: () => Navigator.pop(dialog, true),
            child: Text(context.tr('解散')),
          ),
        ],
      ),
    );
    if (confirmed != true || !mounted) return;
    await act(() async {
      await roster.disband(room.id);
      if (mounted) Navigator.pop(context);
    });
  }

  Future<void> menu(Room room, Rect anchor) async {
    final choice = await showGlassMenu<_RoomAction>(
      context,
      anchor: anchor,
      width: 220,
      items: [
        GlassMenuItem(
          value: _RoomAction.rename,
          icon: Icons.edit_outlined,
          label: context.tr('改名'),
        ),
        GlassMenuItem(
          value: _RoomAction.members,
          icon: Icons.group_outlined,
          label: context.tr('管理成员'),
          enabled: room.revision != null,
        ),
        GlassMenuItem(
          value: _RoomAction.disband,
          icon: Icons.delete_outline_rounded,
          label: context.tr('解散群聊'),
          separated: true,
        ),
      ],
    );
    if (!mounted) return;
    switch (choice) {
      case _RoomAction.rename:
        await rename(room);
      case _RoomAction.members:
        await Navigator.of(context).push(
          MaterialPageRoute<String>(
            builder: (_) => RoomMembersPage(roster: roster, room: room),
          ),
        );
      case _RoomAction.disband:
        await disband(room);
      case null:
    }
  }

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: roster,
    builder: (context, _) {
      final theme = Theme.of(context);
      final c = theme.colorScheme;
      final room = roster.room(widget.roomId);
      if (room == null) {
        return Scaffold(
          appBar: AppBar(),
          body: Center(
            child: roster.loading
                ? const CircularProgressIndicator()
                : Text(context.tr('这个群聊已不存在')),
          ),
        );
      }
      final feed = roster.feed(room.id);
      final state = roster.states[room.id];
      final pauses = pausedDiscussions(feed.events, state?.maxContinues ?? 5);
      final live = replyingMembers(feed.events);
      final busy = live.isNotEmpty || state?.working == true;
      final lines = [
        for (final event in feed.events)
          // Who is replying shows under the title, so the log skips
          // turn.started lines rather than saying it twice.
          if (event.lineKind != null && event.kind != 'turn.started') event,
      ].reversed.toList();
      final token = mentionToken();
      final suggestions = token == null
          ? const <({String tag, String title})>[]
          : roomCompletions(token.word, room);
      return Scaffold(
        appBar: AppBar(
          titleSpacing: 0,
          title: Row(
            children: [
              RoomAvatar(room: room, roster: roster, size: 34),
              const SizedBox(width: 10),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(
                      room.name.isEmpty ? context.tr('群聊') : room.name,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: const TextStyle(
                        fontSize: 16,
                        fontWeight: FontWeight.w700,
                      ),
                    ),
                    Text(
                      busy
                          ? context.strings.format('{names} 正在回复…', {
                              'names': live.isEmpty
                                  ? context.tr('成员')
                                  : live
                                        .map((id) => room.memberLabel(id) ?? id)
                                        .join('、'),
                            })
                          : context.strings.format('{count} 个成员', {
                              'count': room.members.length,
                            }),
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: TextStyle(
                        fontSize: 12,
                        fontWeight: FontWeight.w400,
                        color: c.onSurfaceVariant,
                      ),
                    ),
                  ],
                ),
              ),
            ],
          ),
          actions: [
            Builder(
              builder: (anchor) => IconButton(
                tooltip: context.tr('更多'),
                onPressed: acting
                    ? null
                    : () => menu(room, globalRectOf(anchor)),
                icon: const Icon(Icons.more_horiz_rounded),
              ),
            ),
          ],
        ),
        body: SafeArea(
          top: false,
          child: Column(
            children: [
              if (feed.error != null)
                MaterialBanner(
                  content: Text(feed.error!),
                  actions: [
                    TextButton(
                      onPressed: () => roster.loadLog(room.id),
                      child: Text(context.tr('重试')),
                    ),
                  ],
                ),
              if (state?.lastError case final String error)
                Padding(
                  padding: const EdgeInsets.fromLTRB(16, 6, 16, 0),
                  child: Text(
                    context.strings.format('有成员失败：{error}', {'error': error}),
                    style: TextStyle(color: c.error, fontSize: 12.5),
                  ),
                ),
              Expanded(
                child: feed.events.isEmpty && feed.loading
                    ? const Center(child: CircularProgressIndicator())
                    : ListView.builder(
                        controller: scroll,
                        reverse: true,
                        padding: const EdgeInsets.fromLTRB(12, 12, 12, 8),
                        itemCount: lines.length + feed.pending.length,
                        itemBuilder: (context, index) {
                          if (index < feed.pending.length) {
                            final text = feed.pending.values
                                .toList()
                                .reversed
                                .elementAt(index);
                            return _Bubble.user(text: text, pending: true);
                          }
                          final event = lines[index - feed.pending.length];
                          return switch (event.lineKind!) {
                            RoomLineKind.user => _Bubble.user(
                              text: event.text,
                              author: event.scheduled,
                            ),
                            RoomLineKind.member => _Bubble.member(
                              text: event.text,
                              author: event.who(room),
                              avatar: roster.agent(
                                room.member(event.member)?.profile ??
                                    event.member,
                              ),
                              roster: roster,
                            ),
                            RoomLineKind.status => _StatusLine(
                              text:
                                  event.statusText(context.strings, room) ?? '',
                            ),
                            RoomLineKind.paused => _PausedLine(
                              pause: pauses[event.seq],
                              onContinue:
                                  pauses[event.seq]?.actionable == true &&
                                      !acting
                                  ? () => act(
                                      () => roster.resume(
                                        room.id,
                                        event.discussion,
                                      ),
                                    )
                                  : null,
                            ),
                          };
                        },
                      ),
              ),
              if (suggestions.isNotEmpty)
                Padding(
                  padding: const EdgeInsets.fromLTRB(12, 0, 12, 4),
                  child: Material(
                    color: c.surfaceContainerLow,
                    borderRadius: BorderRadius.circular(14),
                    clipBehavior: Clip.antiAlias,
                    child: ConstrainedBox(
                      constraints: const BoxConstraints(maxHeight: 176),
                      child: ListView(
                        shrinkWrap: true,
                        padding: EdgeInsets.zero,
                        children: [
                          for (final row in suggestions)
                            ListTile(
                              dense: true,
                              visualDensity: VisualDensity.compact,
                              leading: Icon(
                                row.tag == '@all'
                                    ? Icons.groups_2_outlined
                                    : Icons.smart_toy_outlined,
                                size: 18,
                              ),
                              title: Text(context.tr(row.title)),
                              trailing: Text(
                                row.tag,
                                style: theme.textTheme.labelSmall,
                              ),
                              onTap: () => insertMention(row.tag),
                            ),
                        ],
                      ),
                    ),
                  ),
                ),
              Padding(
                padding: const EdgeInsets.fromLTRB(12, 4, 12, 10),
                child: GlassSurface(
                  radius: 24,
                  child: Padding(
                    padding: const EdgeInsets.fromLTRB(16, 4, 6, 4),
                    child: Row(
                      crossAxisAlignment: CrossAxisAlignment.end,
                      children: [
                        Expanded(
                          child: TextField(
                            controller: draft,
                            focusNode: focus,
                            minLines: 1,
                            maxLines: 6,
                            textInputAction: TextInputAction.newline,
                            decoration: InputDecoration(
                              border: InputBorder.none,
                              enabledBorder: InputBorder.none,
                              focusedBorder: InputBorder.none,
                              filled: false,
                              hintText: context.tr('发消息，用 @ 指定成员，@all 叫所有人'),
                            ),
                          ),
                        ),
                        if (busy)
                          IconButton(
                            tooltip: context.tr('停止'),
                            onPressed: acting
                                ? null
                                : () => act(() => roster.stop(room.id)),
                            icon: const Icon(Icons.stop_circle_outlined),
                          ),
                        IconButton.filled(
                          tooltip: context.tr('发送'),
                          onPressed: draft.text.trim().isEmpty || sending
                              ? null
                              : send,
                          icon: sending
                              ? const SizedBox.square(
                                  dimension: 18,
                                  child: CircularProgressIndicator(
                                    strokeWidth: 2,
                                  ),
                                )
                              : const Icon(Icons.arrow_upward_rounded),
                        ),
                      ],
                    ),
                  ),
                ),
              ),
            ],
          ),
        ),
      );
    },
  );
}

class _Bubble extends StatelessWidget {
  const _Bubble.user({required this.text, this.author, this.pending = false})
    : mine = true,
      avatar = null,
      roster = null;

  const _Bubble.member({
    required this.text,
    required String this.author,
    required this.avatar,
    required this.roster,
  }) : mine = false,
       pending = false;

  final String text;
  final String? author;
  final bool mine, pending;
  final Agent? avatar;
  final AgentRoster? roster;

  @override
  Widget build(BuildContext context) {
    final c = Theme.of(context).colorScheme;
    final bubble = Container(
      constraints: BoxConstraints(
        maxWidth: MediaQuery.sizeOf(context).width * .78,
      ),
      padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 9),
      decoration: BoxDecoration(
        color: mine ? c.primaryContainer : c.surfaceContainerHigh,
        borderRadius: BorderRadius.circular(18),
      ),
      child: SelectableText(
        text,
        style: TextStyle(
          fontSize: 15,
          height: 1.4,
          color: mine ? c.onPrimaryContainer : c.onSurface,
        ),
      ),
    );
    final label = author;
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 4),
      child: Opacity(
        opacity: pending ? .6 : 1,
        child: Row(
          mainAxisAlignment: mine
              ? MainAxisAlignment.end
              : MainAxisAlignment.start,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            if (!mine)
              Padding(
                padding: const EdgeInsets.only(right: 8, top: 2),
                child: avatar != null && roster != null
                    ? AgentAvatar(agent: avatar!, roster: roster!, size: 28)
                    : AgentInitial(
                        initial: (label ?? '?').replaceFirst('@', '').isEmpty
                            ? '?'
                            : (label ?? '?')
                                  .replaceFirst('@', '')[0]
                                  .toUpperCase(),
                        color: c.outline,
                        size: 28,
                      ),
              ),
            Flexible(
              child: Column(
                crossAxisAlignment: mine
                    ? CrossAxisAlignment.end
                    : CrossAxisAlignment.start,
                children: [
                  if (label != null && label.isNotEmpty)
                    Padding(
                      padding: const EdgeInsets.fromLTRB(4, 0, 4, 3),
                      child: Text(
                        label,
                        style: TextStyle(
                          fontSize: 12,
                          fontWeight: FontWeight.w600,
                          color: c.onSurfaceVariant,
                        ),
                      ),
                    ),
                  bubble,
                ],
              ),
            ),
          ],
        ),
      ),
    );
  }
}

class _StatusLine extends StatelessWidget {
  const _StatusLine({required this.text});
  final String text;

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.symmetric(vertical: 6),
    child: Text(
      text,
      textAlign: TextAlign.center,
      style: TextStyle(
        fontSize: 12,
        color: Theme.of(context).colorScheme.onSurfaceVariant,
      ),
    ),
  );
}

class _PausedLine extends StatelessWidget {
  const _PausedLine({required this.pause, required this.onContinue});
  final RoomPause? pause;
  final VoidCallback? onContinue;

  @override
  Widget build(BuildContext context) {
    final c = Theme.of(context).colorScheme;
    final count = pause?.count ?? 0;
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 8),
      child: Column(
        children: [
          Text(
            count > 0
                ? context.strings.format('讨论已暂停：成员已回复 {count} 条', {
                    'count': count,
                  })
                : context.tr('讨论已暂停'),
            textAlign: TextAlign.center,
            style: TextStyle(fontSize: 12.5, color: c.onSurfaceVariant),
          ),
          if (pause?.actionable == true)
            TextButton.icon(
              onPressed: onContinue,
              icon: const Icon(Icons.play_arrow_rounded, size: 18),
              label: Text(context.tr('继续')),
            ),
        ],
      ),
    );
  }
}
