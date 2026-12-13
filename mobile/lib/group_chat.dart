import 'dart:async';

import 'package:material_ui/material_ui.dart';

import 'agent_roster.dart';
import 'agents.dart';
import 'agents_view.dart';
import 'gateway.dart';
import 'message_content.dart' show MessageContent;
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
    final name = await showDialog<String>(
      context: context,
      builder: (_) => _RenameDialog(initial: room.name),
    );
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
      final top = MediaQuery.paddingOf(context).top;
      final members = room.members.length;
      final subtitle = busy
          ? live.isEmpty
                ? context.tr('正在回复…')
                : context.strings.format('{names} 正在回复…', {
                    'names': live
                        .map((id) => room.memberLabel(id) ?? id)
                        .join('、'),
                  })
          : context.strings.format('{count} 个成员', {'count': members});
      final canSend = draft.text.trim().isNotEmpty && !sending;
      final header = Padding(
        padding: EdgeInsets.fromLTRB(12, top + 8, 12, 8),
        child: Row(
          children: [
            GlassIconButton(
              icon: Icons.arrow_back_rounded,
              tooltip: MaterialLocalizations.of(context).backButtonTooltip,
              onPressed: () => Navigator.of(context).maybePop(),
            ),
            const SizedBox(width: 8),
            Expanded(
              child: GlassSurface(
                radius: 22,
                child: SizedBox(
                  height: 44,
                  child: Padding(
                    padding: const EdgeInsetsDirectional.fromSTEB(6, 0, 14, 0),
                    child: Row(
                      children: [
                        RoomAvatar(room: room, roster: roster, size: 32),
                        const SizedBox(width: 9),
                        Expanded(
                          child: Column(
                            mainAxisAlignment: MainAxisAlignment.center,
                            crossAxisAlignment: CrossAxisAlignment.start,
                            children: [
                              Text(
                                room.name.isEmpty
                                    ? context.tr('群聊')
                                    : room.name,
                                maxLines: 1,
                                overflow: TextOverflow.ellipsis,
                                style: theme.textTheme.titleSmall?.copyWith(
                                  fontWeight: FontWeight.w700,
                                  letterSpacing: -.2,
                                  height: 1.2,
                                ),
                              ),
                              Row(
                                children: [
                                  if (busy) ...[
                                    _Pulse(color: c.primary),
                                    const SizedBox(width: 5),
                                  ],
                                  Flexible(
                                    child: Text(
                                      subtitle,
                                      maxLines: 1,
                                      overflow: TextOverflow.ellipsis,
                                      style: theme.textTheme.labelSmall
                                          ?.copyWith(
                                            color: busy
                                                ? c.primary
                                                : c.onSurfaceVariant,
                                            height: 1.2,
                                          ),
                                    ),
                                  ),
                                ],
                              ),
                            ],
                          ),
                        ),
                      ],
                    ),
                  ),
                ),
              ),
            ),
            const SizedBox(width: 8),
            Builder(
              builder: (anchor) => GlassIconButton(
                icon: Icons.more_horiz_rounded,
                tooltip: context.tr('更多'),
                onPressed: acting
                    ? null
                    : () => menu(room, globalRectOf(anchor)),
              ),
            ),
          ],
        ),
      );
      final empty = lines.isEmpty && feed.pending.isEmpty && !feed.loading;
      final log = feed.events.isEmpty && feed.loading
          ? const Center(
              child: SizedBox.square(
                dimension: 22,
                child: CircularProgressIndicator(strokeWidth: 2),
              ),
            )
          : empty
          ? _RoomWelcome(room: room, roster: roster)
          : ListView.builder(
              controller: scroll,
              reverse: true,
              padding: EdgeInsets.fromLTRB(16, 12, 16, top + 76),
              itemCount: lines.length + feed.pending.length,
              itemBuilder: (context, index) {
                if (index < feed.pending.length) {
                  final text = feed.pending.values.toList().reversed.elementAt(
                    index,
                  );
                  return _UserBubble(text: text, pending: true);
                }
                final event = lines[index - feed.pending.length];
                final newer = index - feed.pending.length - 1;
                final previous = index - feed.pending.length + 1;
                // Consecutive lines from one member share one name row.
                final continued =
                    event.lineKind == RoomLineKind.member &&
                    previous < lines.length &&
                    lines[previous].lineKind == RoomLineKind.member &&
                    lines[previous].member == event.member;
                return switch (event.lineKind!) {
                  RoomLineKind.user => _UserBubble(
                    text: event.text,
                    author: event.scheduled,
                  ),
                  RoomLineKind.member => _MemberMessage(
                    text: event.text,
                    author: event.who(room),
                    agent: roster.agent(
                      room.member(event.member)?.profile ?? event.member,
                    ),
                    roster: roster,
                    continued: continued,
                    last: newer < 0,
                  ),
                  RoomLineKind.status => _StatusLine(
                    text: event.statusText(context.strings, room) ?? '',
                  ),
                  RoomLineKind.paused => _PausedLine(
                    pause: pauses[event.seq],
                    onContinue: pauses[event.seq]?.actionable == true && !acting
                        ? () => act(
                            () => roster.resume(room.id, event.discussion),
                          )
                        : null,
                  ),
                };
              },
            );
      return Scaffold(
        body: Stack(
          children: [
            Positioned.fill(
              child: SafeArea(
                top: false,
                child: Column(
                  children: [
                    Expanded(child: log),
                    if (feed.error != null || state?.lastError != null)
                      Padding(
                        padding: const EdgeInsets.fromLTRB(16, 0, 16, 6),
                        child: _Notice(
                          text:
                              feed.error ??
                              context.strings.format('有成员失败：{error}', {
                                'error': state!.lastError!,
                              }),
                          action: feed.error == null ? null : context.tr('重试'),
                          onAction: () => roster.loadLog(room.id),
                        ),
                      ),
                    if (suggestions.isNotEmpty)
                      Padding(
                        padding: const EdgeInsets.fromLTRB(12, 0, 12, 6),
                        child: GlassSurface(
                          radius: 20,
                          child: ConstrainedBox(
                            constraints: const BoxConstraints(maxHeight: 220),
                            child: ListView(
                              shrinkWrap: true,
                              padding: const EdgeInsets.symmetric(vertical: 6),
                              children: [
                                for (final row in suggestions)
                                  _MentionRow(
                                    tag: row.tag,
                                    title: context.tr(row.title),
                                    agent: row.tag == '@all'
                                        ? null
                                        : roster.agent(
                                            room.members
                                                    .where(
                                                      (m) =>
                                                          '@${m.handle}' ==
                                                          row.tag,
                                                    )
                                                    .firstOrNull
                                                    ?.profile ??
                                                '',
                                          ),
                                    roster: roster,
                                    onTap: () => insertMention(row.tag),
                                  ),
                              ],
                            ),
                          ),
                        ),
                      ),
                    Padding(
                      padding: const EdgeInsets.fromLTRB(10, 2, 10, 10),
                      child: GlassSurface(
                        radius: 24,
                        child: Padding(
                          padding: const EdgeInsetsDirectional.fromSTEB(
                            16,
                            4,
                            6,
                            6,
                          ),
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
                                  style: const TextStyle(
                                    fontSize: 16,
                                    height: 1.4,
                                  ),
                                  decoration: InputDecoration(
                                    border: InputBorder.none,
                                    enabledBorder: InputBorder.none,
                                    focusedBorder: InputBorder.none,
                                    filled: false,
                                    isDense: true,
                                    contentPadding: const EdgeInsets.symmetric(
                                      vertical: 10,
                                    ),
                                    hintText: context.tr('发消息，@ 指定成员'),
                                  ),
                                ),
                              ),
                              if (busy)
                                Padding(
                                  padding: const EdgeInsetsDirectional.only(
                                    end: 4,
                                  ),
                                  child: _RoundButton(
                                    tooltip: context.tr('停止'),
                                    icon: Icons.stop_rounded,
                                    filled: false,
                                    onPressed: acting
                                        ? null
                                        : () => act(() => roster.stop(room.id)),
                                  ),
                                ),
                              _RoundButton(
                                tooltip: context.tr('发送'),
                                icon: Icons.arrow_upward_rounded,
                                busy: sending,
                                onPressed: canSend ? send : null,
                              ),
                            ],
                          ),
                        ),
                      ),
                    ),
                  ],
                ),
              ),
            ),
            Positioned(top: 0, left: 0, right: 0, child: header),
          ],
        ),
      );
    },
  );
}

/// What an empty room shows: who is in it and how to talk to them.
class _RoomWelcome extends StatelessWidget {
  const _RoomWelcome({required this.room, required this.roster});
  final Room room;
  final AgentRoster roster;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final c = theme.colorScheme;
    return Center(
      child: SingleChildScrollView(
        padding: const EdgeInsets.fromLTRB(32, 96, 32, 24),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            Wrap(
              spacing: -10,
              children: [
                for (final member in room.members.take(6))
                  Container(
                    decoration: BoxDecoration(
                      shape: BoxShape.circle,
                      border: Border.all(color: c.surface, width: 2.5),
                    ),
                    child: switch (roster.agent(member.profile)) {
                      final Agent agent => AgentAvatar(
                        agent: agent,
                        roster: roster,
                        size: 46,
                      ),
                      null => AgentInitial(
                        initial:
                            member.label
                                .replaceFirst('@', '')
                                .characters
                                .firstOrNull
                                ?.toUpperCase() ??
                            '?',
                        color: c.outline,
                        size: 46,
                      ),
                    },
                  ),
              ],
            ),
            const SizedBox(height: 16),
            Text(
              room.name.isEmpty ? context.tr('群聊') : room.name,
              textAlign: TextAlign.center,
              style: theme.textTheme.titleLarge?.copyWith(
                fontWeight: FontWeight.w700,
              ),
            ),
            const SizedBox(height: 6),
            Text(
              room.members
                  .map((m) => roster.agent(m.profile)?.title ?? m.label)
                  .join('、'),
              textAlign: TextAlign.center,
              style: TextStyle(fontSize: 13.5, color: c.onSurfaceVariant),
            ),
            const SizedBox(height: 18),
            Text(
              context.tr('@ 一个成员单独问它，@all 让大家一起讨论'),
              textAlign: TextAlign.center,
              style: TextStyle(fontSize: 13, color: c.onSurfaceVariant),
            ),
          ],
        ),
      ),
    );
  }
}

/// The user's own line: the same tinted bubble as in a chat.
class _UserBubble extends StatelessWidget {
  const _UserBubble({required this.text, this.author, this.pending = false});

  final String text;
  final String? author;
  final bool pending;

  @override
  Widget build(BuildContext context) {
    final c = Theme.of(context).colorScheme;
    final label = author;
    return Padding(
      padding: const EdgeInsets.only(top: 10, bottom: 6, left: 48),
      child: Opacity(
        opacity: pending ? .55 : 1,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.end,
          children: [
            if (label != null && label.isNotEmpty)
              Padding(
                padding: const EdgeInsets.fromLTRB(4, 0, 4, 4),
                child: Text(
                  label,
                  style: TextStyle(fontSize: 12, color: c.onSurfaceVariant),
                ),
              ),
            Container(
              padding: const EdgeInsets.symmetric(horizontal: 15, vertical: 10),
              decoration: BoxDecoration(
                color: c.secondaryContainer,
                borderRadius: BorderRadius.circular(20),
              ),
              child: SelectableText(
                text,
                style: TextStyle(
                  fontSize: 16,
                  height: 1.45,
                  color: c.onSecondaryContainer,
                ),
              ),
            ),
          ],
        ),
      ),
    );
  }
}

/// A member's reply: avatar and name, then the text as plain Markdown,
/// the way replies read in a chat.
class _MemberMessage extends StatelessWidget {
  const _MemberMessage({
    required this.text,
    required this.author,
    required this.agent,
    required this.roster,
    this.continued = false,
    this.last = false,
  });

  final String text, author;
  final Agent? agent;
  final AgentRoster roster;
  final bool continued, last;

  @override
  Widget build(BuildContext context) {
    final c = Theme.of(context).colorScheme;
    final who = agent;
    final accent = who == null
        ? c.onSurfaceVariant
        : Color(0xff000000 | who.swatch);
    return Padding(
      padding: EdgeInsets.only(top: continued ? 2 : 12, bottom: 4, right: 8),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          if (!continued)
            Padding(
              padding: const EdgeInsets.only(bottom: 6),
              child: Row(
                children: [
                  who != null
                      ? AgentAvatar(agent: who, roster: roster, size: 24)
                      : AgentInitial(
                          initial:
                              author
                                  .replaceFirst('@', '')
                                  .characters
                                  .firstOrNull
                                  ?.toUpperCase() ??
                              '?',
                          color: c.outline,
                          size: 24,
                        ),
                  const SizedBox(width: 8),
                  Flexible(
                    child: Text(
                      who?.title ?? author,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: TextStyle(
                        fontSize: 13,
                        fontWeight: FontWeight.w700,
                        color: accent,
                      ),
                    ),
                  ),
                ],
              ),
            ),
          Padding(
            padding: const EdgeInsetsDirectional.only(start: 32),
            child: MessageContent(
              body: text,
              gateway: roster.gateway,
              profile: who?.name ?? '',
              session: null,
            ),
          ),
        ],
      ),
    );
  }
}

class _MentionRow extends StatelessWidget {
  const _MentionRow({
    required this.tag,
    required this.title,
    required this.agent,
    required this.roster,
    required this.onTap,
  });

  final String tag, title;
  final Agent? agent;
  final AgentRoster roster;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final c = Theme.of(context).colorScheme;
    final who = agent;
    return InkWell(
      onTap: onTap,
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 8),
        child: Row(
          children: [
            if (who != null)
              AgentAvatar(agent: who, roster: roster, size: 28)
            else
              Container(
                width: 28,
                height: 28,
                decoration: BoxDecoration(
                  color: c.primary.withValues(alpha: .12),
                  shape: BoxShape.circle,
                ),
                child: Icon(
                  Icons.groups_2_outlined,
                  size: 17,
                  color: c.primary,
                ),
              ),
            const SizedBox(width: 10),
            Expanded(
              child: Text(
                title,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: TextStyle(
                  fontSize: 15,
                  fontWeight: FontWeight.w500,
                  color: c.onSurface,
                ),
              ),
            ),
            Text(
              tag,
              style: TextStyle(fontSize: 13, color: c.onSurfaceVariant),
            ),
          ],
        ),
      ),
    );
  }
}

/// Send and stop, as round buttons like the chat composer's.
class _RoundButton extends StatelessWidget {
  const _RoundButton({
    required this.tooltip,
    required this.icon,
    required this.onPressed,
    this.filled = true,
    this.busy = false,
  });

  final String tooltip;
  final IconData icon;
  final VoidCallback? onPressed;
  final bool filled, busy;

  @override
  Widget build(BuildContext context) {
    final c = Theme.of(context).colorScheme;
    final enabled = onPressed != null;
    final background = filled
        ? enabled
              ? c.onSurface
              : c.onSurface.withValues(alpha: .1)
        : c.onSurface.withValues(alpha: .07);
    final foreground = filled
        ? enabled
              ? c.surface
              : c.onSurface.withValues(alpha: .35)
        : c.onSurface;
    return Tooltip(
      message: tooltip,
      child: Material(
        color: background,
        shape: const CircleBorder(),
        clipBehavior: Clip.antiAlias,
        child: InkWell(
          onTap: onPressed,
          child: SizedBox.square(
            dimension: 40,
            child: Center(
              child: busy
                  ? SizedBox.square(
                      dimension: 16,
                      child: CircularProgressIndicator(
                        strokeWidth: 2,
                        color: foreground,
                      ),
                    )
                  : Icon(icon, size: 21, color: foreground),
            ),
          ),
        ),
      ),
    );
  }
}

/// A small breathing dot for "someone is replying".
class _Pulse extends StatefulWidget {
  const _Pulse({required this.color});
  final Color color;

  @override
  State<_Pulse> createState() => _PulseState();
}

class _PulseState extends State<_Pulse> with SingleTickerProviderStateMixin {
  late final controller = AnimationController(
    vsync: this,
    duration: const Duration(milliseconds: 1100),
  )..repeat(reverse: true);

  @override
  void dispose() {
    controller.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => FadeTransition(
    opacity: Tween(begin: .35, end: 1.0).animate(controller),
    child: Container(
      width: 7,
      height: 7,
      decoration: BoxDecoration(color: widget.color, shape: BoxShape.circle),
    ),
  );
}

/// A soft inline notice for a failure, with an optional action.
class _Notice extends StatelessWidget {
  const _Notice({required this.text, this.action, this.onAction});
  final String text;
  final String? action;
  final VoidCallback? onAction;

  @override
  Widget build(BuildContext context) {
    final c = Theme.of(context).colorScheme;
    return Material(
      color: c.errorContainer.withValues(alpha: .6),
      borderRadius: BorderRadius.circular(14),
      child: Padding(
        padding: const EdgeInsets.fromLTRB(14, 8, 6, 8),
        child: Row(
          children: [
            Icon(Icons.error_outline_rounded, size: 18, color: c.error),
            const SizedBox(width: 8),
            Expanded(
              child: Text(
                text,
                style: TextStyle(fontSize: 13, color: c.onErrorContainer),
              ),
            ),
            if (action != null)
              TextButton(onPressed: onAction, child: Text(action!)),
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
  Widget build(BuildContext context) {
    final c = Theme.of(context).colorScheme;
    if (text.isEmpty) return const SizedBox.shrink();
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 8),
      child: Center(
        child: Container(
          padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 3),
          decoration: BoxDecoration(
            color: c.onSurface.withValues(alpha: .05),
            borderRadius: BorderRadius.circular(10),
          ),
          child: Text(
            text,
            textAlign: TextAlign.center,
            style: TextStyle(fontSize: 11.5, color: c.onSurfaceVariant),
          ),
        ),
      ),
    );
  }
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
      padding: const EdgeInsets.symmetric(vertical: 10),
      child: Center(
        child: Material(
          color: glassGroupColor(context),
          borderRadius: BorderRadius.circular(16),
          child: Padding(
            padding: const EdgeInsetsDirectional.fromSTEB(14, 6, 6, 6),
            child: Row(
              mainAxisSize: MainAxisSize.min,
              children: [
                Icon(
                  Icons.pause_circle_outline_rounded,
                  size: 17,
                  color: c.onSurfaceVariant,
                ),
                const SizedBox(width: 6),
                Text(
                  count > 0
                      ? context.strings.format('讨论已暂停：成员已回复 {count} 条', {
                          'count': count,
                        })
                      : context.tr('讨论已暂停'),
                  style: TextStyle(fontSize: 12.5, color: c.onSurfaceVariant),
                ),
                if (pause?.actionable == true) ...[
                  const SizedBox(width: 4),
                  TextButton.icon(
                    onPressed: onContinue,
                    style: TextButton.styleFrom(
                      visualDensity: VisualDensity.compact,
                    ),
                    icon: const Icon(Icons.play_arrow_rounded, size: 18),
                    label: Text(context.tr('继续')),
                  ),
                ],
              ],
            ),
          ),
        ),
      ),
    );
  }
}

/// The rename dialog owns its field, so the field outlives the dialog's
/// closing animation instead of being disposed under it.
class _RenameDialog extends StatefulWidget {
  const _RenameDialog({required this.initial});
  final String initial;

  @override
  State<_RenameDialog> createState() => _RenameDialogState();
}

class _RenameDialogState extends State<_RenameDialog> {
  late final field = TextEditingController(text: widget.initial);

  @override
  void dispose() {
    field.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => AlertDialog(
    title: Text(context.tr('群聊改名')),
    content: TextField(
      controller: field,
      autofocus: true,
      decoration: InputDecoration(hintText: context.tr('群聊名称')),
      onSubmitted: (value) => Navigator.pop(context, value.trim()),
    ),
    actions: [
      TextButton(
        onPressed: () => Navigator.pop(context),
        child: Text(context.tr('取消')),
      ),
      FilledButton(
        onPressed: () => Navigator.pop(context, field.text.trim()),
        child: Text(context.tr('保存')),
      ),
    ],
  );
}
