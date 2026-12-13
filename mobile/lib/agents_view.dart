import 'dart:async';
import 'dart:typed_data';
import 'dart:ui' as ui;

import 'package:image_picker/image_picker.dart';
import 'package:material_ui/material_ui.dart';

import 'agent_roster.dart';
import 'agents.dart';
import 'appearance.dart' show sessionGroup;
import 'cron_page.dart' show cronScheduleLabel;
import 'gateway.dart';
import 'library_shortcuts.dart';
import 'mobile_locale.dart';
import 'mobile_themes.dart' show CustomThemeTokens, ThemeColor;
import 'ui_kit.dart';

/// An agent's picture, else its initial on its colour.
class AgentAvatar extends StatelessWidget {
  const AgentAvatar({
    super.key,
    required this.agent,
    required this.roster,
    this.size = 32,
  });

  final Agent agent;
  final AgentRoster roster;
  final double size;

  @override
  Widget build(BuildContext context) {
    final picture = roster.avatars[agent.name];
    if (picture != null) {
      return ClipOval(
        child: Image.memory(
          picture,
          width: size,
          height: size,
          fit: BoxFit.cover,
          gaplessPlayback: true,
          excludeFromSemantics: true,
        ),
      );
    }
    return AgentInitial(
      initial: agent.initial,
      color: Color(0xff000000 | agent.swatch),
      size: size,
    );
  }
}

class AgentInitial extends StatelessWidget {
  const AgentInitial({
    super.key,
    required this.initial,
    required this.color,
    this.size = 32,
  });

  final String initial;
  final Color color;
  final double size;

  @override
  Widget build(BuildContext context) => Container(
    width: size,
    height: size,
    alignment: Alignment.center,
    decoration: BoxDecoration(color: color, shape: BoxShape.circle),
    child: Text(
      initial,
      style: TextStyle(
        color: Colors.white,
        fontSize: size * .44,
        fontWeight: FontWeight.w700,
        height: 1,
      ),
    ),
  );
}

/// Several members' avatars, overlapped.
class RoomAvatar extends StatelessWidget {
  const RoomAvatar({
    super.key,
    required this.room,
    required this.roster,
    this.size = 32,
  });

  final Room room;
  final AgentRoster roster;
  final double size;

  @override
  Widget build(BuildContext context) {
    final members = room.members.take(2).toList();
    final small = size * .62;
    final surface = Theme.of(context).colorScheme.surface;
    Widget face(RoomMember member) {
      final agent = roster.agent(member.profile);
      return Container(
        decoration: BoxDecoration(
          shape: BoxShape.circle,
          border: Border.all(color: surface, width: 1.5),
        ),
        child: agent != null
            ? AgentAvatar(agent: agent, roster: roster, size: small)
            : AgentInitial(
                initial: member.label.replaceFirst('@', '').isEmpty
                    ? '?'
                    : member.label.replaceFirst('@', '')[0].toUpperCase(),
                color: Color(0xff000000 | agentColors[0]),
                size: small,
              ),
      );
    }

    if (members.isEmpty) {
      return Icon(Icons.groups_2_outlined, size: size * .8);
    }
    return SizedBox.square(
      dimension: size,
      child: Stack(
        children: [
          Positioned(left: 0, top: 0, child: face(members.first)),
          if (members.length > 1)
            Positioned(right: 0, bottom: 0, child: face(members[1])),
        ],
      ),
    );
  }
}

class ActivityDot extends StatelessWidget {
  const ActivityDot({super.key, required this.activity});
  final AgentActivity activity;

  @override
  Widget build(BuildContext context) => Tooltip(
    message: context.tr(activity.label),
    child: Semantics(
      label: context.tr(activity.label),
      child: Container(
        width: 8,
        height: 8,
        decoration: BoxDecoration(
          color: Color(0xff000000 | activity.color),
          shape: BoxShape.circle,
        ),
      ),
    ),
  );
}

/// The sidebar's 智能体 tab: agents, group chats, then hidden agents.
class AgentsSection extends StatefulWidget {
  const AgentsSection({
    super.key,
    required this.roster,
    required this.onOpenAgent,
    required this.onOpenRoom,
    required this.onNewAgent,
    required this.onNewRoom,
    required this.onEditAgent,
    this.selected,
  });

  final AgentRoster roster;
  final void Function(Agent agent) onOpenAgent;
  final void Function(Room room) onOpenRoom;
  final VoidCallback onNewAgent;
  final VoidCallback onNewRoom;
  final void Function(Agent agent) onEditAgent;

  /// The agent whose Bot Chat is the open tab, drawn selected.
  final String? selected;

  @override
  State<AgentsSection> createState() => _AgentsSectionState();
}

class _AgentsSectionState extends State<AgentsSection> {
  bool showHidden = false;

  @override
  void initState() {
    super.initState();
    widget.roster.watch();
  }

  @override
  void didUpdateWidget(AgentsSection old) {
    super.didUpdateWidget(old);
    if (!identical(old.roster, widget.roster)) {
      old.roster.unwatch();
      widget.roster.watch();
    }
  }

  @override
  void dispose() {
    widget.roster.unwatch();
    super.dispose();
  }

  /// Same strong heading as the sessions tab's 置顶, with a quiet count.
  Widget heading(String label, int count, {Widget? trailing}) {
    final theme = Theme.of(context);
    final title = Padding(
      padding: const EdgeInsetsDirectional.fromSTEB(12, 16, 10, 6),
      child: Semantics(
        header: true,
        child: Text.rich(
          TextSpan(
            children: [
              TextSpan(text: context.tr(label)),
              if (count > 0)
                TextSpan(
                  text: '  $count',
                  style: TextStyle(
                    fontWeight: FontWeight.w500,
                    color: theme.colorScheme.onSurfaceVariant,
                  ),
                ),
            ],
          ),
          style: theme.textTheme.titleSmall?.copyWith(
            fontWeight: FontWeight.w700,
          ),
        ),
      ),
    );
    if (trailing == null) return title;
    return Row(
      crossAxisAlignment: CrossAxisAlignment.end,
      children: [
        Expanded(child: title),
        Padding(
          padding: const EdgeInsetsDirectional.only(end: 2, bottom: 1),
          child: trailing,
        ),
      ],
    );
  }

  /// Short time like the conversation list: a clock time today, else a
  /// month and day.
  String stamp(double seconds) {
    if (seconds <= 0) return '';
    final time = DateTime.fromMillisecondsSinceEpoch((seconds * 1000).round());
    final local = MaterialLocalizations.of(context);
    return sessionGroup(time, now: DateTime.now()).label == '今天'
        ? local.formatTimeOfDay(
            TimeOfDay.fromDateTime(time),
            alwaysUse24HourFormat: MediaQuery.alwaysUse24HourFormatOf(context),
          )
        : local.formatShortMonthDay(time);
  }

  Widget row({
    required Widget leading,
    required String title,
    String? subtitle,
    String time = '',
    AgentActivity? activity,
    bool selected = false,
    required VoidCallback onTap,
    VoidCallback? onLongPress,
    bool muted = false,
  }) {
    final c = Theme.of(context).colorScheme;
    final radius = BorderRadius.circular(14);
    final background = selected
        ? CustomThemeTokens.read(context, ThemeColor.selection) ??
              c.secondaryContainer
        : Colors.transparent;
    final strong = selected || activity == AgentActivity.unread;
    return Semantics(
      container: true,
      selected: selected,
      child: Material(
        color: background,
        borderRadius: radius,
        child: InkWell(
          borderRadius: radius,
          onTap: onTap,
          onLongPress: onLongPress,
          onSecondaryTap: onLongPress,
          child: ConstrainedBox(
            constraints: const BoxConstraints(minHeight: 60),
            child: Padding(
              padding: const EdgeInsetsDirectional.fromSTEB(10, 8, 12, 8),
              child: Row(
                children: [
                  Opacity(opacity: muted ? .5 : 1, child: leading),
                  const SizedBox(width: 12),
                  Expanded(
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      mainAxisSize: MainAxisSize.min,
                      children: [
                        Row(
                          children: [
                            Expanded(
                              child: Text(
                                title,
                                maxLines: 1,
                                overflow: TextOverflow.ellipsis,
                                style: TextStyle(
                                  fontSize: 15,
                                  fontWeight: strong
                                      ? FontWeight.w700
                                      : FontWeight.w500,
                                  color: muted
                                      ? c.onSurfaceVariant
                                      : selected
                                      ? c.onSecondaryContainer
                                      : c.onSurface,
                                  height: 1.3,
                                ),
                              ),
                            ),
                            if (time.isNotEmpty)
                              Padding(
                                padding: const EdgeInsetsDirectional.only(
                                  start: 10,
                                ),
                                child: Text(
                                  time,
                                  style: TextStyle(
                                    fontSize: 11,
                                    color: c.onSurfaceVariant,
                                  ),
                                ),
                              ),
                          ],
                        ),
                        if (subtitle != null && subtitle.isNotEmpty)
                          Padding(
                            padding: const EdgeInsets.only(top: 3),
                            child: Row(
                              children: [
                                Expanded(
                                  child: Text(
                                    subtitle,
                                    maxLines: 1,
                                    overflow: TextOverflow.ellipsis,
                                    style: TextStyle(
                                      fontSize: 12.5,
                                      color: c.onSurfaceVariant,
                                      height: 1.3,
                                    ),
                                  ),
                                ),
                                if (activity != null)
                                  Padding(
                                    padding: const EdgeInsetsDirectional.only(
                                      start: 10,
                                    ),
                                    child: ActivityDot(activity: activity),
                                  ),
                              ],
                            ),
                          )
                        else if (activity != null)
                          Padding(
                            padding: const EdgeInsets.only(top: 4),
                            child: ActivityDot(activity: activity),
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
    );
  }

  Widget agentRow(Agent agent) {
    final roster = widget.roster;
    final opening = roster.opening.contains(agent.name);
    final preview = agent.preview.trim().split('\n').first;
    void details() => showAgentDetails(
      context,
      roster: roster,
      agent: agent,
      onOpen: widget.onOpenAgent,
      onEdit: widget.onEditAgent,
    );
    return row(
      leading: AgentAvatar(agent: agent, roster: roster, size: 40),
      title: agent.title,
      subtitle: opening
          ? context.tr('正在打开…')
          : preview.isNotEmpty
          ? preview
          : agent.description.isNotEmpty
          ? agent.description
          : '@${agentHandle(agent.name, roster.taken)}',
      time: stamp(agent.lastActive),
      activity: roster.agentActivity(agent),
      selected: widget.selected == agent.name,
      muted: agent.hidden,
      onTap: () => widget.onOpenAgent(agent),
      onLongPress: details,
    );
  }

  Widget roomRow(Room room) {
    final roster = widget.roster;
    final names = room.members
        .map((m) => roster.agent(m.profile)?.title ?? m.label)
        .join('、');
    return row(
      leading: RoomAvatar(room: room, roster: roster, size: 40),
      title: room.name.isEmpty ? context.tr('群聊') : room.name,
      subtitle: context.strings.format('{count} 人 · {names}', {
        'count': room.members.length,
        'names': names,
      }),
      time: stamp(room.updatedAt),
      activity: roster.roomActivity(room),
      onTap: () => widget.onOpenRoom(room),
    );
  }

  /// A soft card in place of an empty list, with the one thing to do.
  Widget emptyCard({
    required IconData icon,
    required String title,
    required String detail,
    required String action,
    required VoidCallback onTap,
  }) {
    final c = Theme.of(context).colorScheme;
    return Padding(
      padding: const EdgeInsets.fromLTRB(6, 2, 6, 4),
      child: Material(
        color: glassGroupColor(context),
        borderRadius: BorderRadius.circular(18),
        clipBehavior: Clip.antiAlias,
        child: InkWell(
          onTap: onTap,
          child: Padding(
            padding: const EdgeInsets.fromLTRB(14, 14, 10, 14),
            child: Row(
              children: [
                Container(
                  width: 40,
                  height: 40,
                  decoration: BoxDecoration(
                    color: c.primary.withValues(alpha: .1),
                    shape: BoxShape.circle,
                  ),
                  child: Icon(icon, size: 21, color: c.primary),
                ),
                const SizedBox(width: 12),
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text(
                        context.tr(title),
                        style: TextStyle(
                          fontSize: 14.5,
                          fontWeight: FontWeight.w600,
                          color: c.onSurface,
                        ),
                      ),
                      const SizedBox(height: 2),
                      Text(
                        context.tr(detail),
                        style: TextStyle(
                          fontSize: 12.5,
                          color: c.onSurfaceVariant,
                          height: 1.3,
                        ),
                      ),
                    ],
                  ),
                ),
                const SizedBox(width: 8),
                Text(
                  context.tr(action),
                  style: TextStyle(
                    fontSize: 13.5,
                    fontWeight: FontWeight.w600,
                    color: c.primary,
                  ),
                ),
                Icon(Icons.chevron_right_rounded, size: 18, color: c.primary),
              ],
            ),
          ),
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: widget.roster,
    builder: (context, _) {
      final roster = widget.roster;
      final c = Theme.of(context).colorScheme;
      final visible = roster.visible;
      final hidden = roster.hiddenAgents;
      final groups = roster.groupsCapable == true;
      final shortcuts = Padding(
        padding: const EdgeInsets.fromLTRB(6, 6, 6, 2),
        child: LibraryShortcuts(
          items: [
            LibraryShortcut(
              icon: Icons.person_add_alt_rounded,
              label: context.tr('新建智能体'),
              onTap: roster.loaded ? widget.onNewAgent : null,
            ),
            LibraryShortcut(
              icon: Icons.group_add_outlined,
              label: context.tr('新建群聊'),
              onTap: roster.loaded && groups ? widget.onNewRoom : null,
            ),
          ],
        ),
      );
      if (!roster.loaded) {
        return Padding(
          padding: const EdgeInsets.symmetric(horizontal: 10),
          child: Column(
            children: [
              shortcuts,
              Padding(
                padding: const EdgeInsets.all(32),
                child: Center(
                  child: roster.error != null
                      ? Column(
                          mainAxisSize: MainAxisSize.min,
                          children: [
                            Text(
                              roster.error!,
                              textAlign: TextAlign.center,
                              style: TextStyle(color: c.onSurfaceVariant),
                            ),
                            TextButton(
                              onPressed: roster.refresh,
                              child: Text(context.tr('重试')),
                            ),
                          ],
                        )
                      : const SizedBox.square(
                          dimension: 22,
                          child: CircularProgressIndicator(strokeWidth: 2),
                        ),
                ),
              ),
            ],
          ),
        );
      }
      return Padding(
        padding: const EdgeInsets.symmetric(horizontal: 10),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            shortcuts,
            heading(
              '智能体',
              visible.length,
              trailing: hidden.isEmpty
                  ? null
                  : TextButton.icon(
                      onPressed: () => setState(() => showHidden = !showHidden),
                      style: TextButton.styleFrom(
                        foregroundColor: c.onSurfaceVariant,
                        visualDensity: VisualDensity.compact,
                        textStyle: const TextStyle(
                          fontSize: 12.5,
                          fontWeight: FontWeight.w500,
                        ),
                      ),
                      icon: Icon(
                        showHidden
                            ? Icons.visibility_rounded
                            : Icons.visibility_off_outlined,
                        size: 16,
                      ),
                      label: Text(
                        showHidden
                            ? context.tr('收起已隐藏')
                            : context.strings.format('已隐藏 {count}', {
                                'count': hidden.length,
                              }),
                      ),
                    ),
            ),
            for (final agent in visible) agentRow(agent),
            if (visible.isEmpty)
              emptyCard(
                icon: Icons.smart_toy_outlined,
                title: '还没有智能体',
                detail: '每个智能体有自己的名字、性格和 Bot Chat',
                action: '新建',
                onTap: widget.onNewAgent,
              ),
            if (groups) ...[
              heading('群聊', roster.rooms.length),
              for (final room in roster.rooms) roomRow(room),
              if (roster.rooms.isEmpty)
                emptyCard(
                  icon: Icons.forum_outlined,
                  title: '还没有群聊',
                  detail: '选 2 到 6 个智能体，一起讨论一件事',
                  action: '新建',
                  onTap: widget.onNewRoom,
                ),
            ],
            if (showHidden && hidden.isNotEmpty) ...[
              heading('已隐藏', hidden.length),
              for (final agent in hidden) agentRow(agent),
            ],
            const SizedBox(height: 12),
          ],
        ),
      );
    },
  );
}

String _errorText(Object error) =>
    error is GatewayError ? error.message : '$error';

void _flash(BuildContext context, String text) {
  ScaffoldMessenger.maybeOf(context)
      ?.showSnackBar(SnackBar(content: Text(context.tr(text))));
}

/// An agent's card: who it is, its routines, and what can be done with it.
Future<void> showAgentDetails(
  BuildContext context, {
  required AgentRoster roster,
  required Agent agent,
  required void Function(Agent agent) onOpen,
  required void Function(Agent agent) onEdit,
}) => showGlassSheet<void>(
  context,
  builder: (sheet) => _AgentDetails(
    roster: roster,
    agent: agent,
    onOpen: (agent) {
      Navigator.pop(sheet);
      onOpen(agent);
    },
    onEdit: (agent) {
      Navigator.pop(sheet);
      onEdit(agent);
    },
  ),
);

class _AgentDetails extends StatefulWidget {
  const _AgentDetails({
    required this.roster,
    required this.agent,
    required this.onOpen,
    required this.onEdit,
  });

  final AgentRoster roster;
  final Agent agent;
  final void Function(Agent agent) onOpen;
  final void Function(Agent agent) onEdit;

  @override
  State<_AgentDetails> createState() => _AgentDetailsState();
}

class _AgentDetailsState extends State<_AgentDetails> {
  late final Future<List<AgentRoutine>> routines = widget.roster.routines(
    widget.agent.name,
  );
  bool busy = false;

  Agent get agent => widget.roster.agent(widget.agent.name) ?? widget.agent;

  /// Runs [action]; with [close] the sheet goes away once it succeeds,
  /// so the change shows in the list behind it.
  Future<void> run(
    Future<void> Function() action,
    String done, {
    bool close = false,
  }) async {
    setState(() => busy = true);
    final messenger = ScaffoldMessenger.maybeOf(context);
    final text = context.tr(done);
    try {
      await action();
      if (!mounted) return;
      if (close) {
        Navigator.of(context).pop();
        messenger?.showSnackBar(SnackBar(content: Text(text)));
      } else {
        _flash(context, done);
      }
    } catch (e) {
      if (mounted) _flash(context, _errorText(e));
    } finally {
      if (mounted) setState(() => busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    return ListenableBuilder(
      listenable: widget.roster,
      builder: (context, _) {
        final theme = Theme.of(context);
        final c = theme.colorScheme;
        final agent = this.agent;
        final tag = mentionTag(agent, widget.roster.taken);
        return GlassSheetFrame(
          child: SingleChildScrollView(
            child: Padding(
              padding: const EdgeInsets.fromLTRB(4, 2, 4, 2),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                mainAxisSize: MainAxisSize.min,
                children: [
                  Padding(
                    padding: const EdgeInsets.fromLTRB(6, 2, 0, 0),
                    child: Row(
                      children: [
                        AgentAvatar(
                          agent: agent,
                          roster: widget.roster,
                          size: 52,
                        ),
                        const SizedBox(width: 14),
                        Expanded(
                          child: Column(
                            crossAxisAlignment: CrossAxisAlignment.start,
                            children: [
                              Text(
                                agent.title,
                                maxLines: 1,
                                overflow: TextOverflow.ellipsis,
                                style: theme.textTheme.titleMedium?.copyWith(
                                  fontWeight: FontWeight.w700,
                                ),
                              ),
                              const SizedBox(height: 2),
                              Text(
                                [
                                  '@$tag',
                                  if (agent.name != tag) agent.name,
                                  if (agent.model.isNotEmpty) agent.model,
                                ].join(' · '),
                                maxLines: 1,
                                overflow: TextOverflow.ellipsis,
                                style: TextStyle(
                                  fontSize: 12.5,
                                  color: c.onSurfaceVariant,
                                ),
                              ),
                            ],
                          ),
                        ),
                        _SheetIconButton(
                          icon: Icons.edit_outlined,
                          tooltip: context.tr('编辑资料'),
                          onTap: busy ? null : () => widget.onEdit(agent),
                        ),
                        const SizedBox(width: 8),
                        _SheetIconButton(
                          icon: Icons.copy_all_outlined,
                          tooltip: context.tr('复制'),
                          onTap: busy
                              ? null
                              : () => run(
                                  () => widget.roster.duplicate(agent),
                                  '已复制智能体',
                                  close: true,
                                ),
                        ),
                      ],
                    ),
                  ),
                  if (agent.description.isNotEmpty)
                    Padding(
                      padding: const EdgeInsets.fromLTRB(6, 12, 6, 0),
                      child: Text(
                        agent.description,
                        style: TextStyle(
                          fontSize: 14.5,
                          height: 1.4,
                          color: c.onSurface,
                        ),
                      ),
                    ),
                  const SizedBox(height: 16),
                  SizedBox(
                    height: 50,
                    child: FilledButton.icon(
                      onPressed: busy ? null : () => widget.onOpen(agent),
                      style: FilledButton.styleFrom(
                        backgroundColor: c.onSurface,
                        foregroundColor: c.surface,
                        disabledBackgroundColor: c.onSurface.withValues(
                          alpha: .1,
                        ),
                        shape: const StadiumBorder(),
                        textStyle: const TextStyle(
                          fontSize: 15.5,
                          fontWeight: FontWeight.w600,
                        ),
                      ),
                      icon: const Icon(
                        Icons.chat_bubble_outline_rounded,
                        size: 19,
                      ),
                      label: Text(botChatTitle),
                    ),
                  ),
                  const SizedBox(height: 12),
                  GlassGroup(
                    children: [
                      GlassListRow(
                        icon: Icons.visibility_off_outlined,
                        title: context.tr('从列表隐藏'),
                        subtitle: context.tr('隐藏后它照常工作，也还能被 @'),
                        onTap: busy ? null : () => toggleHidden(agent),
                        trailing: Switch(
                          value: agent.hidden,
                          onChanged: busy ? null : (_) => toggleHidden(agent),
                        ),
                      ),
                    ],
                  ),
                  FutureBuilder(
                    future: routines,
                    builder: (context, snapshot) {
                      final rows = snapshot.data ?? const <AgentRoutine>[];
                      // Nothing to show until there is a routine: no empty
                      // heading, no "none yet" line.
                      if (rows.isEmpty) return const SizedBox.shrink();
                      return Column(
                        crossAxisAlignment: CrossAxisAlignment.stretch,
                        mainAxisSize: MainAxisSize.min,
                        children: [
                          Padding(
                            padding: const EdgeInsets.fromLTRB(16, 18, 16, 8),
                            child: Text(
                              context.tr('定时任务'),
                              style: theme.textTheme.labelMedium?.copyWith(
                                color: c.onSurfaceVariant,
                                fontWeight: FontWeight.w600,
                                letterSpacing: .2,
                              ),
                            ),
                          ),
                          GlassGroup(
                            children: [
                              for (final routine in rows)
                                GlassListRow(
                                  icon: routine.enabled
                                      ? Icons.schedule_rounded
                                      : Icons.pause_circle_outline_rounded,
                                  title: routine.title.isEmpty
                                      ? context.tr('未命名任务')
                                      : routine.title,
                                  subtitle: routine.enabled
                                      ? cronScheduleLabel(context, routine.job)
                                      : '${cronScheduleLabel(context, routine.job)}'
                                            ' · ${context.tr('已暂停')}',
                                ),
                            ],
                          ),
                        ],
                      );
                    },
                  ),
                ],
              ),
            ),
          ),
        );
      },
    );
  }

  /// Flips the hidden flag in place; the switch shows the result, and the
  /// list behind the sheet follows through the roster.
  Future<void> toggleHidden(Agent agent) async {
    setState(() => busy = true);
    try {
      await widget.roster.setHidden(agent, !agent.hidden);
    } catch (e) {
      if (mounted) _flash(context, _errorText(e));
    } finally {
      if (mounted) setState(() => busy = false);
    }
  }
}

/// A small round icon button for the agent sheet's header.
class _SheetIconButton extends StatelessWidget {
  const _SheetIconButton({
    required this.icon,
    required this.tooltip,
    required this.onTap,
  });

  final IconData icon;
  final String tooltip;
  final VoidCallback? onTap;

  @override
  Widget build(BuildContext context) {
    final c = Theme.of(context).colorScheme;
    return Tooltip(
      message: tooltip,
      child: Material(
        color: glassGroupColor(context),
        shape: const CircleBorder(),
        clipBehavior: Clip.antiAlias,
        child: InkWell(
          onTap: onTap,
          child: SizedBox.square(
            dimension: 40,
            child: Icon(
              icon,
              size: 19,
              color: onTap == null
                  ? c.onSurface.withValues(alpha: .38)
                  : c.onSurface,
            ),
          ),
        ),
      ),
    );
  }
}

/// Square PNG for an agent picture, centre-cropped to [size].
Future<Uint8List> squareAvatar(Uint8List bytes, {int size = 96}) async {
  final codec = await ui.instantiateImageCodec(bytes);
  final frame = await codec.getNextFrame();
  final image = frame.image;
  final side = image.width < image.height ? image.width : image.height;
  final recorder = ui.PictureRecorder();
  final canvas = Canvas(recorder);
  canvas.drawImageRect(
    image,
    Rect.fromLTWH(
      (image.width - side) / 2,
      (image.height - side) / 2,
      side.toDouble(),
      side.toDouble(),
    ),
    Rect.fromLTWH(0, 0, size.toDouble(), size.toDouble()),
    Paint()..filterQuality = FilterQuality.high,
  );
  final square = await recorder.endRecording().toImage(size, size);
  final data = await square.toByteData(format: ui.ImageByteFormat.png);
  image.dispose();
  square.dispose();
  return data!.buffer.asUint8List();
}

/// Create an agent, or edit one when [editing] is set.
class AgentFormPage extends StatefulWidget {
  const AgentFormPage({super.key, required this.roster, this.editing});

  final AgentRoster roster;
  final Agent? editing;

  @override
  State<AgentFormPage> createState() => _AgentFormPageState();
}

class _AgentFormPageState extends State<AgentFormPage> {
  late final name = TextEditingController();
  late final title = TextEditingController(text: widget.editing?.title ?? '');
  late final about = TextEditingController(
    text: widget.editing?.description ?? '',
  );
  late int? color = widget.editing?.color;
  bool cloneDefault = true;
  bool busy = false;
  String? error;

  /// A new picture, or null for no change; [clearAvatar] removes it.
  Uint8List? avatar;
  bool clearAvatar = false;

  bool get editing => widget.editing != null;

  @override
  void dispose() {
    name.dispose();
    title.dispose();
    about.dispose();
    super.dispose();
  }

  Future<void> pickAvatar() async {
    try {
      final file = await ImagePicker().pickImage(source: ImageSource.gallery);
      if (file == null) return;
      final png = await squareAvatar(await file.readAsBytes());
      if (mounted) {
        setState(() {
          avatar = png;
          clearAvatar = false;
        });
      }
    } catch (e) {
      if (mounted) setState(() => error = context.tr('无法读取这张图片'));
    }
  }

  String? validate() {
    if (editing) return null;
    final value = name.text.trim();
    if (value.isEmpty) return '请填写配置档案名';
    if (!validProfileName(value)) {
      return '配置档案名只能用小写字母、数字、- 和 _，并以字母或数字开头';
    }
    if (widget.roster.agent(value) != null) return '已有同名的配置档案';
    return null;
  }

  Future<void> save() async {
    final problem = validate();
    if (problem != null) {
      setState(() => error = context.tr(problem));
      return;
    }
    setState(() {
      busy = true;
      error = null;
    });
    final roster = widget.roster;
    try {
      final shown = title.text.trim();
      final description = about.text.trim();
      if (widget.editing case final agent?) {
        await roster.configure(agent, {
          'title': shown.isEmpty ? agent.name : shown,
          'description': description.isEmpty ? null : description,
          'color': color == null ? null : agentColorText(color!),
        });
        if (avatar != null) {
          await roster.setAvatar(agent.name, avatar);
        } else if (clearAvatar) {
          await roster.setAvatar(agent.name, null);
        }
      } else {
        final profile = name.text.trim();
        await roster.create(
          name: profile,
          title: shown.isEmpty ? profile : shown,
          description: description,
          color: color,
          cloneDefault: cloneDefault,
          avatar: avatar,
        );
      }
      if (mounted) Navigator.pop(context, true);
    } catch (e) {
      if (mounted) {
        setState(() {
          busy = false;
          error = _errorText(e);
        });
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    final c = Theme.of(context).colorScheme;
    final editing = widget.editing;
    final preview = editing != null && avatar == null && !clearAvatar
        ? AgentAvatar(agent: editing, roster: widget.roster, size: 72)
        : avatar != null
        ? ClipOval(child: Image.memory(avatar!, width: 72, height: 72))
        : AgentInitial(
            initial: Agent(
              name: name.text.trim().isEmpty ? '?' : name.text.trim(),
              title: title.text.trim().isEmpty
                  ? (editing?.name ?? name.text.trim())
                  : title.text.trim(),
            ).initial,
            color: Color(
              0xff000000 |
                  (color ??
                      Agent(
                        name: editing?.name ?? name.text.trim(),
                        title: '',
                      ).swatch),
            ),
            size: 72,
          );
    final hasPicture =
        avatar != null || (editing?.hasAvatar == true && !clearAvatar);
    return Scaffold(
      appBar: _FormBar(
        title: context.tr(editing == null ? '新建智能体' : '编辑资料'),
        action: context.tr(editing == null ? '创建' : '保存'),
        busy: busy,
        onPressed: busy ? null : save,
      ),
      body: SafeArea(
        top: false,
        child: ListView(
          padding: const EdgeInsets.fromLTRB(14, 6, 14, 28),
          children: [
            Center(
              child: Column(
                children: [
                  Stack(
                    clipBehavior: Clip.none,
                    children: [
                      InkWell(
                        customBorder: const CircleBorder(),
                        onTap: busy ? null : pickAvatar,
                        child: preview,
                      ),
                      Positioned(
                        right: -2,
                        bottom: -2,
                        child: Material(
                          color: c.onSurface,
                          shape: CircleBorder(
                            side: BorderSide(color: c.surface, width: 2.5),
                          ),
                          child: InkWell(
                            customBorder: const CircleBorder(),
                            onTap: busy ? null : pickAvatar,
                            child: Padding(
                              padding: const EdgeInsets.all(6),
                              child: Icon(
                                Icons.photo_camera_outlined,
                                size: 15,
                                color: c.surface,
                              ),
                            ),
                          ),
                        ),
                      ),
                    ],
                  ),
                  const SizedBox(height: 8),
                  SizedBox(
                    height: 32,
                    child: hasPicture
                        ? TextButton(
                            onPressed: busy
                                ? null
                                : () => setState(() {
                                    avatar = null;
                                    clearAvatar = true;
                                  }),
                            child: Text(context.tr('移除头像')),
                          )
                        : Center(
                            child: Text(
                              context.tr('点头像换一张图片'),
                              style: TextStyle(
                                fontSize: 12.5,
                                color: c.onSurfaceVariant,
                              ),
                            ),
                          ),
                  ),
                ],
              ),
            ),
            const SizedBox(height: 14),
            _FormCard(
              title: context.tr('资料'),
              children: [
                if (editing == null)
                  _FormField(
                    label: context.tr('配置档案名'),
                    controller: name,
                    enabled: !busy,
                    hint: 'researcher',
                    helper: context.tr('小写字母、数字、- 和 _，创建后不能改'),
                    onChanged: (_) => setState(() {}),
                  ),
                _FormField(
                  label: context.tr('显示名称'),
                  controller: title,
                  enabled: !busy,
                  hint: editing?.name ?? context.tr('例如：研究助手'),
                  onChanged: (_) => setState(() {}),
                ),
                _FormField(
                  label: context.tr('简介'),
                  controller: about,
                  enabled: !busy,
                  minLines: 2,
                  maxLines: 5,
                  hint: context.tr('它负责什么，别人什么时候该找它'),
                ),
              ],
            ),
            SettingsGroup(
              title: context.tr('颜色'),
              children: [
                Padding(
                  padding: const EdgeInsets.fromLTRB(16, 14, 16, 14),
                  child: Wrap(
                    spacing: 12,
                    runSpacing: 12,
                    children: [
                      for (final swatch in agentColors)
                        Semantics(
                          button: true,
                          selected: color == swatch,
                          label: agentColorText(swatch),
                          child: InkWell(
                            customBorder: const CircleBorder(),
                            onTap: busy
                                ? null
                                : () => setState(
                                    () =>
                                        color = color == swatch ? null : swatch,
                                  ),
                            child: AnimatedContainer(
                              duration: const Duration(milliseconds: 140),
                              width: 32,
                              height: 32,
                              decoration: BoxDecoration(
                                color: Color(0xff000000 | swatch),
                                shape: BoxShape.circle,
                                boxShadow: [
                                  if (color == swatch)
                                    BoxShadow(
                                      color: Color(0xff000000 | swatch)
                                          .withValues(alpha: .45),
                                      spreadRadius: 3,
                                    ),
                                ],
                                border: Border.all(
                                  color: color == swatch
                                      ? c.surface
                                      : Colors.transparent,
                                  width: 2.5,
                                ),
                              ),
                              child: color == swatch
                                  ? const Icon(
                                      Icons.check_rounded,
                                      size: 16,
                                      color: Colors.white,
                                    )
                                  : null,
                            ),
                          ),
                        ),
                    ],
                  ),
                ),
              ],
            ),
            if (editing == null)
              SettingsGroup(
                title: context.tr('模型'),
                children: [
                  SwitchListTile(
                    value: cloneDefault,
                    onChanged: busy
                        ? null
                        : (on) => setState(() => cloneDefault = on),
                    title: Text(context.tr('沿用默认档案的模型和设置')),
                  ),
                ],
              ),
            if (error != null) _FormError(text: error!),
          ],
        ),
      ),
    );
  }
}

/// A settings-style card whose dividers line up with its text fields.
class _FormCard extends StatelessWidget {
  const _FormCard({required this.title, required this.children});
  final String title;
  final List<Widget> children;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final c = theme.colorScheme;
    return Padding(
      padding: const EdgeInsets.only(bottom: 22),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Padding(
            padding: const EdgeInsets.fromLTRB(16, 0, 16, 8),
            child: Text(
              title,
              style: theme.textTheme.labelMedium?.copyWith(
                color: c.onSurfaceVariant,
                fontWeight: FontWeight.w600,
                letterSpacing: .2,
              ),
            ),
          ),
          Material(
            color: c.surface,
            shape: RoundedRectangleBorder(
              borderRadius: BorderRadius.circular(24),
              side: BorderSide(color: c.outlineVariant, width: .8),
            ),
            clipBehavior: Clip.antiAlias,
            child: Column(
              children: [
                for (final (index, child) in children.indexed) ...[
                  if (index > 0)
                    Divider(
                      height: 1,
                      indent: 16,
                      endIndent: 16,
                      color: c.outlineVariant,
                    ),
                  child,
                ],
              ],
            ),
          ),
        ],
      ),
    );
  }
}

/// The floating bar of a form page: close, title, and one action pill.
class _FormBar extends StatelessWidget implements PreferredSizeWidget {
  const _FormBar({
    required this.title,
    required this.action,
    required this.onPressed,
    this.busy = false,
  });

  final String title, action;
  final VoidCallback? onPressed;
  final bool busy;

  @override
  Size get preferredSize => const Size.fromHeight(72);

  @override
  Widget build(BuildContext context) {
    final c = Theme.of(context).colorScheme;
    final enabled = onPressed != null;
    return SafeArea(
      bottom: false,
      child: Padding(
        padding: const EdgeInsets.fromLTRB(14, 14, 14, 10),
        child: Row(
          children: [
            GlassIconButton(
              icon: Icons.close_rounded,
              tooltip: MaterialLocalizations.of(context).closeButtonTooltip,
              onPressed: () => Navigator.of(context).maybePop(),
            ),
            Expanded(
              child: Text(
                title,
                textAlign: TextAlign.center,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: Theme.of(context).textTheme.titleMedium
                    ?.copyWith(fontWeight: FontWeight.w700),
              ),
            ),
            SizedBox(
              height: 40,
              child: FilledButton(
                onPressed: onPressed,
                style: FilledButton.styleFrom(
                  backgroundColor: c.onSurface,
                  foregroundColor: c.surface,
                  disabledBackgroundColor: c.onSurface.withValues(alpha: .1),
                  disabledForegroundColor: c.onSurface.withValues(alpha: .38),
                  padding: const EdgeInsets.symmetric(horizontal: 18),
                  shape: const StadiumBorder(),
                  textStyle: const TextStyle(fontWeight: FontWeight.w600),
                ),
                child: busy
                    ? SizedBox.square(
                        dimension: 16,
                        child: CircularProgressIndicator(
                          strokeWidth: 2,
                          color: enabled ? c.surface : c.onSurfaceVariant,
                        ),
                      )
                    : Text(action),
              ),
            ),
          ],
        ),
      ),
    );
  }
}

/// A labelled, borderless text field inside a settings card.
class _FormField extends StatelessWidget {
  const _FormField({
    required this.label,
    required this.controller,
    this.hint,
    this.helper,
    this.enabled = true,
    this.minLines = 1,
    this.maxLines = 1,
    this.onChanged,
  });

  final String label;
  final TextEditingController controller;
  final String? hint, helper;
  final bool enabled;
  final int minLines, maxLines;
  final ValueChanged<String>? onChanged;

  @override
  Widget build(BuildContext context) {
    final c = Theme.of(context).colorScheme;
    return Padding(
      padding: const EdgeInsets.fromLTRB(16, 12, 16, 10),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(
            label,
            style: TextStyle(
              fontSize: 12.5,
              fontWeight: FontWeight.w600,
              color: c.onSurfaceVariant,
            ),
          ),
          TextField(
            controller: controller,
            enabled: enabled,
            autocorrect: false,
            minLines: minLines,
            maxLines: maxLines,
            onChanged: onChanged,
            style: const TextStyle(fontSize: 16, height: 1.4),
            decoration: InputDecoration(
              border: InputBorder.none,
              enabledBorder: InputBorder.none,
              focusedBorder: InputBorder.none,
              disabledBorder: InputBorder.none,
              filled: false,
              isDense: true,
              contentPadding: const EdgeInsets.only(top: 6, bottom: 2),
              hintText: hint,
              hintStyle: TextStyle(
                color: c.onSurfaceVariant.withValues(alpha: .6),
              ),
            ),
          ),
          if (helper != null)
            Padding(
              padding: const EdgeInsets.only(top: 4),
              child: Text(
                helper!,
                style: TextStyle(fontSize: 12, color: c.onSurfaceVariant),
              ),
            ),
        ],
      ),
    );
  }
}

class _FormError extends StatelessWidget {
  const _FormError({required this.text});
  final String text;

  @override
  Widget build(BuildContext context) {
    final c = Theme.of(context).colorScheme;
    return Padding(
      padding: const EdgeInsets.fromLTRB(4, 0, 4, 12),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Icon(Icons.error_outline_rounded, size: 18, color: c.error),
          const SizedBox(width: 6),
          Expanded(
            child: Text(text, style: TextStyle(color: c.error, fontSize: 13.5)),
          ),
        ],
      ),
    );
  }
}

/// Pick 2–6 agents: for a new group chat, or a room's members.
class RoomMembersPage extends StatefulWidget {
  const RoomMembersPage({super.key, required this.roster, this.room});

  final AgentRoster roster;

  /// Editing this room's members; null creates a room.
  final Room? room;

  @override
  State<RoomMembersPage> createState() => _RoomMembersPageState();
}

class _RoomMembersPageState extends State<RoomMembersPage> {
  final name = TextEditingController();
  late final List<Json> candidates = widget.room == null
      ? const []
      : widget.roster.memberCandidates(widget.room!);
  late final Set<String> picked = {
    for (final member in widget.room?.members ?? const <RoomMember>[])
      member.memberId,
  };
  bool busy = false;
  String? error;

  @override
  void dispose() {
    name.dispose();
    super.dispose();
  }

  /// (id, agent, label) of every row the page offers.
  List<(String, Agent?, String)> get choices {
    final roster = widget.roster;
    if (widget.room == null) {
      return [
        for (final agent in roster.agents)
          if (!agent.hidden && roster.canSeat(agent.name))
            (agent.name, agent, agent.title),
      ];
    }
    return [
      for (final row in candidates)
        (
          '${row['member_id']}',
          roster.agent('${row['profile']}'),
          '${row['display_name'] ?? ''}'.isNotEmpty
              ? '${row['display_name']}'
              : roster.agent('${row['profile']}')?.title ?? '@${row['handle']}',
        ),
    ];
  }

  bool locked(String id) =>
      widget.room?.members.any(
        (m) => m.memberId == id && AgentRoster.lockedMember(m),
      ) ==
      true;

  bool get unchanged {
    final room = widget.room;
    return room != null &&
        picked.length == room.members.length &&
        room.members.every((m) => picked.contains(m.memberId));
  }

  void toggle(String id) {
    if (locked(id)) return;
    setState(() {
      error = null;
      if (!picked.remove(id) && picked.length < maxRoomMembers) {
        picked.add(id);
      }
    });
  }

  Future<void> save() async {
    final roster = widget.roster;
    setState(() {
      busy = true;
      error = null;
    });
    try {
      if (widget.room case final room?) {
        await roster.updateMembers(room, [
          for (final row in candidates)
            if (picked.contains('${row['member_id']}')) row,
        ]);
        if (mounted) Navigator.pop(context, room.id);
      } else {
        final agents = [
          for (final agent in roster.agents)
            if (picked.contains(agent.name)) agent,
        ];
        final typed = name.text.trim();
        final id = await roster.createRoom(
          typed.isEmpty ? agents.map((a) => a.title).join('、') : typed,
          agents,
        );
        if (mounted) Navigator.pop(context, id);
      }
    } catch (e) {
      if (mounted) {
        setState(() {
          busy = false;
          error = _errorText(e);
        });
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    final c = Theme.of(context).colorScheme;
    final choices = this.choices;
    final ready =
        !busy &&
        picked.length >= minRoomMembers &&
        picked.length <= maxRoomMembers &&
        !unchanged;
    return Scaffold(
      appBar: _FormBar(
        title: context.tr(widget.room == null ? '新建群聊' : '管理成员'),
        action: context.tr(widget.room == null ? '创建' : '保存'),
        busy: busy,
        onPressed: ready ? save : null,
      ),
      body: SafeArea(
        top: false,
        child: ListView(
          padding: const EdgeInsets.fromLTRB(14, 6, 14, 28),
          children: [
            if (widget.room == null)
              SettingsGroup(
                title: context.tr('群聊'),
                children: [
                  _FormField(
                    label: context.tr('群聊名称'),
                    controller: name,
                    enabled: !busy,
                    hint: context.tr('不填就用成员名字'),
                  ),
                ],
              ),
            SettingsGroup(
              title: context.strings.format('成员 · 已选 {count}/{max}', {
                'count': picked.length,
                'max': maxRoomMembers,
              }),
              children: [
                if (choices.isEmpty)
                  Padding(
                    padding: const EdgeInsets.all(16),
                    child: Text(
                      context.tr('网关没有可以加入群聊的智能体'),
                      style: TextStyle(color: c.onSurfaceVariant),
                    ),
                  )
                else
                  for (final (id, agent, label) in choices)
                    _MemberChoice(
                      label: label,
                      detail: agent?.description ?? '',
                      leading: agent != null
                          ? AgentAvatar(
                              agent: agent,
                              roster: widget.roster,
                              size: 34,
                            )
                          : CircleAvatar(
                              radius: 17,
                              backgroundColor: c.surfaceContainerHighest,
                              child: Icon(
                                Icons.person_outline_rounded,
                                size: 18,
                                color: c.onSurfaceVariant,
                              ),
                            ),
                      picked: picked.contains(id),
                      locked: locked(id),
                      onTap: busy || locked(id) ? null : () => toggle(id),
                    ),
              ],
            ),
            Padding(
              padding: const EdgeInsets.fromLTRB(16, 0, 16, 12),
              child: Text(
                context.tr('选 2 到 6 个智能体。@ 一个成员只让它回复，@all 让大家轮流讨论。'),
                style: TextStyle(fontSize: 12.5, color: c.onSurfaceVariant),
              ),
            ),
            if (error != null) _FormError(text: error!),
          ],
        ),
      ),
    );
  }
}

/// One agent in the member picker, with a round check on the right.
class _MemberChoice extends StatelessWidget {
  const _MemberChoice({
    required this.label,
    required this.detail,
    required this.leading,
    required this.picked,
    required this.locked,
    required this.onTap,
  });

  final String label, detail;
  final Widget leading;
  final bool picked, locked;
  final VoidCallback? onTap;

  @override
  Widget build(BuildContext context) {
    final c = Theme.of(context).colorScheme;
    return Semantics(
      checked: picked,
      button: true,
      child: InkWell(
        onTap: onTap,
        child: ConstrainedBox(
          constraints: const BoxConstraints(minHeight: 60),
          child: Padding(
            padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 8),
            child: Row(
              children: [
                leading,
                const SizedBox(width: 8),
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    mainAxisSize: MainAxisSize.min,
                    children: [
                      Text(
                        label,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: TextStyle(
                          fontSize: 15,
                          fontWeight: picked
                              ? FontWeight.w600
                              : FontWeight.w500,
                          color: c.onSurface,
                        ),
                      ),
                      if (detail.isNotEmpty || locked)
                        Text(
                          locked ? context.tr('不能移出这个群') : detail,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: TextStyle(
                            fontSize: 12.5,
                            color: c.onSurfaceVariant,
                          ),
                        ),
                    ],
                  ),
                ),
                const SizedBox(width: 10),
                AnimatedContainer(
                  duration: const Duration(milliseconds: 140),
                  width: 24,
                  height: 24,
                  decoration: BoxDecoration(
                    shape: BoxShape.circle,
                    color: picked
                        ? (locked ? c.onSurfaceVariant : c.onSurface)
                        : Colors.transparent,
                    border: Border.all(
                      color: picked ? Colors.transparent : c.outline,
                      width: 1.6,
                    ),
                  ),
                  child: picked
                      ? Icon(Icons.check_rounded, size: 16, color: c.surface)
                      : null,
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}
