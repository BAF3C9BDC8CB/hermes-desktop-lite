part of 'chat.dart';

extension _ChatAgents on _ChatPageState {
  void showBotChatCompactNotice() {
    ScaffoldMessenger.of(context).showSnackBar(
      SnackBar(
        content: Text(context.tr('这个聊天不会重置：Bot Chat 是一段连续的对话，已改为压缩上下文')),
      ),
    );
  }

  /// `/new` picked from the command menu in a Bot Chat: send `/compress`.
  Future<void> compactBotChat() async {
    const original = '/compress';
    final command = await prepareSlash(original);
    if (!mounted || (command != null && command.prompt == null)) return;
    await submitMessage(
      original: original,
      caption: command?.prompt ?? original,
      commandDisplay: command?.display,
    );
  }
}

/// An empty Bot Chat: who the agent is and what this chat is for.
class _BotChatStart extends StatelessWidget {
  const _BotChatStart({required this.agent, required this.roster});
  final Agent agent;
  final AgentRoster roster;

  @override
  Widget build(BuildContext context) {
    if (MediaQuery.viewInsetsOf(context).bottom > 0) {
      return const SizedBox.expand();
    }
    final theme = Theme.of(context);
    final colors = theme.colorScheme;
    return Align(
      alignment: Alignment.bottomCenter,
      child: SingleChildScrollView(
        reverse: true,
        padding: const EdgeInsets.fromLTRB(28, 16, 28, 24),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            AgentAvatar(agent: agent, roster: roster, size: 64),
            const SizedBox(height: 14),
            Text(
              agent.title,
              textAlign: TextAlign.center,
              style: theme.textTheme.headlineSmall?.copyWith(
                fontWeight: FontWeight.w700,
                letterSpacing: -.4,
              ),
            ),
            const SizedBox(height: 2),
            Text(
              '@${agentHandle(agent.name, roster.taken)}',
              style: theme.textTheme.bodyMedium?.copyWith(
                color: colors.onSurfaceVariant,
              ),
            ),
            if (agent.description.isNotEmpty) ...[
              const SizedBox(height: 12),
              Text(
                agent.description,
                textAlign: TextAlign.center,
                style: theme.textTheme.bodyLarge?.copyWith(height: 1.45),
              ),
            ],
            const SizedBox(height: 16),
            Text(
              context.tr('这是你和它的一段连续对话，它会记住这里聊过的内容'),
              textAlign: TextAlign.center,
              style: theme.textTheme.bodySmall?.copyWith(
                color: colors.onSurfaceVariant,
              ),
            ),
          ],
        ),
      ),
    );
  }
}
