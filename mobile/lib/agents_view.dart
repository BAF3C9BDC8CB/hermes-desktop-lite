import 'dart:async';
import 'dart:typed_data';
import 'dart:ui' as ui;

import 'package:image_picker/image_picker.dart';
import 'package:material_ui/material_ui.dart';

import 'agent_roster.dart';
import 'agents.dart';
import 'gateway.dart';
import 'mobile_locale.dart';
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
    required this.onEditAgent,
  });

  final AgentRoster roster;
  final void Function(Agent agent) onOpenAgent;
  final void Function(Room room) onOpenRoom;
  final VoidCallback onNewAgent;
  final void Function(Agent agent) onEditAgent;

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

  Widget heading(String label, {Widget? trailing}) => Padding(
    padding: const EdgeInsetsDirectional.fromSTEB(22, 18, 10, 6),
    child: Row(
      children: [
        Expanded(
          child: Semantics(
            header: true,
            child: Text(
              context.tr(label),
              style: Theme.of(context).textTheme.titleSmall
                  ?.copyWith(fontWeight: FontWeight.w700),
            ),
          ),
        ),
        ?trailing,
      ],
    ),
  );

  Widget row({
    required Widget leading,
    required String title,
    String? subtitle,
    AgentActivity? activity,
    bool selected = false,
    required VoidCallback onTap,
    VoidCallback? onMore,
    bool muted = false,
  }) {
    final c = Theme.of(context).colorScheme;
    final radius = BorderRadius.circular(12);
    return Material(
      color: Colors.transparent,
      borderRadius: radius,
      child: InkWell(
        borderRadius: radius,
        onTap: onTap,
        onLongPress: onMore,
        child: Padding(
          padding: const EdgeInsetsDirectional.fromSTEB(10, 7, 4, 7),
          child: Row(
            children: [
              Opacity(opacity: muted ? .55 : 1, child: leading),
              const SizedBox(width: 11),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    Text(
                      title,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: TextStyle(
                        fontSize: 15,
                        fontWeight: activity == AgentActivity.unread
                            ? FontWeight.w700
                            : FontWeight.w500,
                        color: muted ? c.onSurfaceVariant : c.onSurface,
                        height: 1.3,
                      ),
                    ),
                    if (subtitle != null && subtitle.isNotEmpty)
                      Text(
                        subtitle,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: TextStyle(
                          fontSize: 12.5,
                          color: c.onSurfaceVariant,
                          height: 1.3,
                        ),
                      ),
                  ],
                ),
              ),
              if (activity != null)
                Padding(
                  padding: const EdgeInsets.symmetric(horizontal: 8),
                  child: ActivityDot(activity: activity),
                ),
              if (onMore != null)
                IconButton(
                  tooltip: context.tr('更多'),
                  onPressed: onMore,
                  icon: Icon(
                    Icons.more_horiz_rounded,
                    size: 20,
                    color: c.onSurfaceVariant,
                  ),
                )
              else
                const SizedBox(width: 8),
            ],
          ),
        ),
      ),
    );
  }

  Widget agentRow(Agent agent) {
    final roster = widget.roster;
    final opening = roster.opening.contains(agent.name);
    return row(
      leading: AgentAvatar(agent: agent, roster: roster, size: 34),
      title: agent.title,
      subtitle: opening
          ? context.tr('正在打开…')
          : agent.preview.trim().isNotEmpty
          ? agent.preview.trim().split('\n').first
          : agent.description,
      activity: roster.agentActivity(agent),
      muted: agent.hidden,
      onTap: () => widget.onOpenAgent(agent),
      onMore: () => showAgentDetails(
        context,
        roster: roster,
        agent: agent,
        onOpen: widget.onOpenAgent,
        onEdit: widget.onEditAgent,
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
      if (!roster.loaded) {
        return Padding(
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
        );
      }
      return Padding(
        padding: const EdgeInsets.symmetric(horizontal: 10),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            heading('智能体'),
            for (final agent in visible) agentRow(agent),
            if (visible.isEmpty)
              row(
                leading: Icon(
                  Icons.add_circle_outline_rounded,
                  color: c.onSurfaceVariant,
                ),
                title: context.tr('新建智能体'),
                onTap: widget.onNewAgent,
              ),
            if (roster.groupsCapable == true) ...[
              heading('群聊'),
              for (final room in roster.rooms)
                row(
                  leading: RoomAvatar(room: room, roster: roster, size: 34),
                  title: room.name.isEmpty ? context.tr('群聊') : room.name,
                  subtitle: room.members.map((m) => m.label).join('、'),
                  activity: roster.roomActivity(room),
                  onTap: () => widget.onOpenRoom(room),
                ),
              if (roster.rooms.isEmpty)
                Padding(
                  padding: const EdgeInsets.fromLTRB(12, 2, 12, 6),
                  child: Text(
                    context.tr('还没有群聊。点新建，选 2 到 6 个智能体一起聊。'),
                    style: TextStyle(fontSize: 13, color: c.onSurfaceVariant),
                  ),
                ),
            ],
            if (hidden.isNotEmpty) ...[
              Padding(
                padding: const EdgeInsets.only(top: 10),
                child: TextButton.icon(
                  style: TextButton.styleFrom(
                    alignment: AlignmentDirectional.centerStart,
                    foregroundColor: c.onSurfaceVariant,
                  ),
                  onPressed: () => setState(() => showHidden = !showHidden),
                  icon: Icon(
                    showHidden
                        ? Icons.expand_less_rounded
                        : Icons.expand_more_rounded,
                    size: 18,
                  ),
                  label: Text(
                    context.strings.format('已隐藏（{count}）', {
                      'count': hidden.length,
                    }),
                  ),
                ),
              ),
              if (showHidden)
                for (final agent in hidden) agentRow(agent),
            ],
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

  Future<void> run(Future<void> Function() action, String done) async {
    setState(() => busy = true);
    try {
      await action();
      if (mounted) _flash(context, done);
    } catch (e) {
      if (mounted) _flash(context, _errorText(e));
    } finally {
      if (mounted) setState(() => busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final c = Theme.of(context).colorScheme;
    final agent = this.agent;
    final tag = mentionTag(agent, widget.roster.taken);
    return ListenableBuilder(
      listenable: widget.roster,
      builder: (context, _) => GlassSheetFrame(
        child: SingleChildScrollView(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            mainAxisSize: MainAxisSize.min,
            children: [
              Padding(
                padding: const EdgeInsets.fromLTRB(10, 4, 10, 14),
                child: Row(
                  children: [
                    AgentAvatar(agent: agent, roster: widget.roster, size: 52),
                    const SizedBox(width: 14),
                    Expanded(
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          Text(
                            agent.title,
                            style: Theme.of(context).textTheme.titleMedium
                                ?.copyWith(fontWeight: FontWeight.w700),
                          ),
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
                  ],
                ),
              ),
              if (agent.description.isNotEmpty)
                Padding(
                  padding: const EdgeInsets.fromLTRB(12, 0, 12, 14),
                  child: Text(agent.description),
                ),
              Row(
                children: [
                  Expanded(
                    child: GlassTile(
                      icon: Icons.chat_bubble_outline_rounded,
                      label: botChatTitle,
                      onTap: busy ? null : () => widget.onOpen(agent),
                    ),
                  ),
                  const SizedBox(width: 8),
                  Expanded(
                    child: GlassTile(
                      icon: Icons.edit_outlined,
                      label: context.tr('编辑资料'),
                      onTap: busy ? null : () => widget.onEdit(agent),
                    ),
                  ),
                  const SizedBox(width: 8),
                  Expanded(
                    child: GlassTile(
                      icon: Icons.copy_all_outlined,
                      label: context.tr('复制'),
                      onTap: busy
                          ? null
                          : () => run(
                              () => widget.roster.duplicate(agent),
                              '已复制智能体',
                            ),
                    ),
                  ),
                ],
              ),
              const SizedBox(height: 8),
              GlassGroup(
                children: [
                  GlassListRow(
                    icon: agent.hidden
                        ? Icons.visibility_outlined
                        : Icons.visibility_off_outlined,
                    title: context.tr(agent.hidden ? '显示在列表里' : '从列表隐藏'),
                    subtitle: context.tr('隐藏后它照常工作，也还能被 @'),
                    onTap: busy
                        ? null
                        : () => run(
                            () => widget.roster.setHidden(agent, !agent.hidden),
                            agent.hidden ? '已显示' : '已隐藏',
                          ),
                  ),
                ],
              ),
              Padding(
                padding: const EdgeInsets.fromLTRB(12, 16, 12, 6),
                child: Text(
                  context.tr('定时任务'),
                  style: Theme.of(context).textTheme.labelMedium?.copyWith(
                    color: c.onSurfaceVariant,
                    fontWeight: FontWeight.w600,
                  ),
                ),
              ),
              FutureBuilder(
                future: routines,
                builder: (context, snapshot) {
                  if (snapshot.connectionState != ConnectionState.done) {
                    return const Padding(
                      padding: EdgeInsets.all(12),
                      child: Center(
                        child: SizedBox.square(
                          dimension: 18,
                          child: CircularProgressIndicator(strokeWidth: 2),
                        ),
                      ),
                    );
                  }
                  final rows = snapshot.data ?? const <AgentRoutine>[];
                  if (snapshot.hasError || rows.isEmpty) {
                    return Padding(
                      padding: const EdgeInsets.fromLTRB(12, 0, 12, 8),
                      child: Text(
                        context.tr(
                          snapshot.hasError ? '无法读取定时任务' : '这个智能体还没有定时任务',
                        ),
                        style: TextStyle(color: c.onSurfaceVariant),
                      ),
                    );
                  }
                  return GlassGroup(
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
                              ? routine.schedule
                              : '${routine.schedule} · ${context.tr('已暂停')}',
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
      appBar: AppBar(
        title: Text(context.tr(editing == null ? '新建智能体' : '编辑资料')),
        actions: [
          Padding(
            padding: const EdgeInsets.only(right: 8),
            child: FilledButton(
              onPressed: busy ? null : save,
              child: busy
                  ? const SizedBox.square(
                      dimension: 16,
                      child: CircularProgressIndicator(strokeWidth: 2),
                    )
                  : Text(context.tr(editing == null ? '创建' : '保存')),
            ),
          ),
        ],
      ),
      body: SafeArea(
        child: ListView(
          padding: const EdgeInsets.fromLTRB(18, 8, 18, 32),
          children: [
            Center(
              child: Column(
                children: [
                  preview,
                  const SizedBox(height: 6),
                  Row(
                    mainAxisSize: MainAxisSize.min,
                    children: [
                      TextButton(
                        onPressed: busy ? null : pickAvatar,
                        child: Text(context.tr('选择头像')),
                      ),
                      if (hasPicture)
                        TextButton(
                          onPressed: busy
                              ? null
                              : () => setState(() {
                                  avatar = null;
                                  clearAvatar = true;
                                }),
                          child: Text(context.tr('移除头像')),
                        ),
                    ],
                  ),
                ],
              ),
            ),
            const SizedBox(height: 12),
            if (editing == null) ...[
              TextField(
                controller: name,
                enabled: !busy,
                autocorrect: false,
                onChanged: (_) => setState(() {}),
                decoration: InputDecoration(
                  labelText: context.tr('配置档案名'),
                  helperText: context.tr('小写字母、数字、- 和 _，创建后不能改'),
                ),
              ),
              const SizedBox(height: 14),
            ],
            TextField(
              controller: title,
              enabled: !busy,
              onChanged: (_) => setState(() {}),
              decoration: InputDecoration(
                labelText: context.tr('显示名称'),
                hintText: editing?.name ?? context.tr('例如：研究助手'),
              ),
            ),
            const SizedBox(height: 14),
            TextField(
              controller: about,
              enabled: !busy,
              minLines: 2,
              maxLines: 5,
              decoration: InputDecoration(
                labelText: context.tr('简介'),
                hintText: context.tr('它负责什么，别人什么时候该找它'),
              ),
            ),
            const SizedBox(height: 18),
            Text(
              context.tr('颜色'),
              style: Theme.of(context).textTheme.labelLarge,
            ),
            const SizedBox(height: 8),
            Wrap(
              spacing: 10,
              runSpacing: 10,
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
                              () => color = color == swatch ? null : swatch,
                            ),
                      child: Container(
                        width: 34,
                        height: 34,
                        decoration: BoxDecoration(
                          color: Color(0xff000000 | swatch),
                          shape: BoxShape.circle,
                          border: Border.all(
                            color: color == swatch
                                ? c.onSurface
                                : Colors.transparent,
                            width: 2.5,
                          ),
                        ),
                        child: color == swatch
                            ? const Icon(
                                Icons.check_rounded,
                                size: 18,
                                color: Colors.white,
                              )
                            : null,
                      ),
                    ),
                  ),
              ],
            ),
            if (editing == null) ...[
              const SizedBox(height: 14),
              SwitchListTile(
                contentPadding: EdgeInsets.zero,
                value: cloneDefault,
                onChanged: busy
                    ? null
                    : (on) => setState(() => cloneDefault = on),
                title: Text(context.tr('沿用默认档案的模型和设置')),
              ),
            ],
            if (error != null)
              Padding(
                padding: const EdgeInsets.only(top: 14),
                child: Text(error!, style: TextStyle(color: c.error)),
              ),
          ],
        ),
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
      appBar: AppBar(
        title: Text(context.tr(widget.room == null ? '新建群聊' : '管理成员')),
        actions: [
          Padding(
            padding: const EdgeInsets.only(right: 8),
            child: FilledButton(
              onPressed: ready ? save : null,
              child: busy
                  ? const SizedBox.square(
                      dimension: 16,
                      child: CircularProgressIndicator(strokeWidth: 2),
                    )
                  : Text(context.tr(widget.room == null ? '创建' : '保存')),
            ),
          ),
        ],
      ),
      body: SafeArea(
        child: ListView(
          padding: const EdgeInsets.fromLTRB(14, 8, 14, 32),
          children: [
            if (widget.room == null) ...[
              TextField(
                controller: name,
                enabled: !busy,
                decoration: InputDecoration(
                  labelText: context.tr('群聊名称'),
                  hintText: context.tr('不填就用成员名字'),
                ),
              ),
              const SizedBox(height: 16),
            ],
            Padding(
              padding: const EdgeInsets.fromLTRB(4, 0, 4, 8),
              child: Text(
                context.strings.format('选 2 到 6 个成员 · 已选 {count} 个', {
                  'count': picked.length,
                }),
                style: TextStyle(color: c.onSurfaceVariant),
              ),
            ),
            if (choices.isEmpty)
              Padding(
                padding: const EdgeInsets.all(12),
                child: Text(
                  context.tr('网关没有可以加入群聊的智能体'),
                  style: TextStyle(color: c.onSurfaceVariant),
                ),
              )
            else
              GlassGroup(
                children: [
                  for (final (id, agent, label) in choices)
                    CheckboxListTile(
                      value: picked.contains(id),
                      onChanged: busy || locked(id) ? null : (_) => toggle(id),
                      secondary: agent != null
                          ? AgentAvatar(
                              agent: agent,
                              roster: widget.roster,
                              size: 32,
                            )
                          : const Icon(Icons.person_outline_rounded),
                      title: Text(
                        label,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                      ),
                      subtitle: agent == null || agent.description.isEmpty
                          ? null
                          : Text(
                              agent.description,
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                            ),
                    ),
                ],
              ),
            if (error != null)
              Padding(
                padding: const EdgeInsets.only(top: 14),
                child: Text(error!, style: TextStyle(color: c.error)),
              ),
          ],
        ),
      ),
    );
  }
}
